pub(super) const LCD_KEPT: &str = r#"\A(?:LSS Raw Data/(?:Chromatogram Ch\d+|Chromatogram Status|StatusLog Ch\d+|StatusLog Status|Back Chromato Status|LC Checksum V\d+|Operation Log|2D Data Item(?: U)?)|PDA 3D Raw Data/.*|LSS Data Processing(?: Original)?/PT-.*|Chromatogram Parameters/.*)\z"#;
pub(super) const GUMM_ID: &str = r#"<UPD ID="([^"]*)""#;
pub(super) const GUMM_TEXT: &str = r#"<(\w+)(?: [^>]*)?>([^<]+)</(\w+)>"#;
pub(super) const GUMM_NUMBER: &str = r#"\A(?:[-\d.,: ]*|[0-9A-F]{8,16})\z"#;
pub(super) const CHROMELEON: &str = r#"(?-u)((?:Name|Url|Filename|<UserName value)=")([^"]*)(")"#;
/// A `header.xml`'s values: those of a `.cmd` but its Filename and RawDataFilename, which name the
/// export's files, and which the cleaner writes as the names a release gives them before it masks
/// (`sequency_engine.instruments.own_names`).
pub(super) const CHROMELEON_HEADER: &str = r#"(?-u)((?:Name|Url|<UserName value)=")([^"]*)(")"#;
pub(super) const PERSONAL: &str =
    r#"(?i-u)user|operator|owner|creator|login|submitter|analyst|sign"#;
pub(super) const MFX_FILE: &str =
    r#"(?-u)(<File Path=")([^"]+)(" IdentifierAlgorithm="MD5" Identifier=")([0-9a-fA-F]{32})(")"#;
pub(super) const BINARY_PATH_0: &str = r#"(?-u)[A-Za-z]:\\[ -~]{3,}"#;
pub(super) const BINARY_PATH_1: &str = r#"(?-u)[A-Za-z]\x00:\x00\\\x00(?:[ -~]\x00){3,}"#;
pub(super) const ANDI: &[&[u8]] = &[
    b"operator_name",
    b"dataset_owner",
    b"sample_name",
    b"sample_id",
    b"sample_id_comments",
    b"source_file_reference",
    b"experiment_title",
    b"administrative_comments",
    b"detection_method_name",
    b"raw_data_table_name",
    b"peak_processing_method_name",
    b"injection_method_name",
];
