pub(super) const LCD_KEPT: &str = r#"\A(?:LSS Raw Data/(?:Chromatogram Ch\d+|Chromatogram Status|StatusLog Ch\d+|StatusLog Status|Back Chromato Status|LC Checksum V\d+|Operation Log|2D Data Item(?: U)?)|PDA 3D Raw Data/.*|LSS Data Processing(?: Original)?/PT-.*|Chromatogram Parameters/.*)\z"#;
pub(super) const GUMM_ID: &str = r#"<UPD ID="([^"]*)""#;
pub(super) const GUMM_TEXT: &str = r#"<(\w+)(?: [^>]*)?>([^<]+)</(\w+)>"#;
pub(super) const GUMM_NUMBER: &str = r#"\A(?:[-\d.,: ]*|[0-9A-F]{8,16})\z"#;
pub(super) const WATERS: &str = r#"(?m-u)^(\$\$ (?:Acquired Name|User Name|Sample Description|Submitter|Job Code|Task Code|Laboratory Name|Conditions|SampleID|Associated Datafile|Plate Desc|Inlet Method|MS Method|Tune Method):[ \t]*)(\S[^\r\n]*?)[ \t]*\r?$"#;
pub(super) const WINDOWS_PATH: &str = r#"(?-u)([ \t])([A-Za-z]:\\[^\r\n]*?)([ \t]*\r?\n)"#;
pub(super) const BRUKER: &str = r#"(?m-u)^(##OWNER=[ \t]*)(\S[^\r\n]*?)[ \t]*\r?$|^(\$\$ )((?:[A-Za-z]:)?[/\\][^\r\n]*?)[ \t]*\r?$"#;
pub(super) const ICON_NMR_USER: &str = r#"(?-u)(ICON-NMR User ID: )([^\r\n>]*?)([ \t]*[\r\n>])"#;
pub(super) const BRUKER_XML: &str = r#"(?-u)( (?:name|owner|creator|source)=")([^"]*)(")"#;
pub(super) const BY_USER: &str = r#"(?-u)(by user ')([^'\r\n]+)(')"#;
pub(super) const ON_HOST: &str = r#"(?-u)(' \()([^()'\r\n]+)(\) by user ')"#;
pub(super) const AUDIT_ENTRY: &str =
    r#"(?-u)(\(\s*\d+,<[^<>\r\n]*>,<)([^<>\r\n]*)(>,<)([^<>\r\n]*)(>)"#;
pub(super) const STAMP: &str = r#"(?m-u)^(\$\$ \d{4}-\d\d-\d\d \d\d:\d\d:\d\d(?:\.\d+)? [+-]\d{4}[ \t]+)(\S[^\r\n]*?)[ \t]*\r?$"#;
pub(super) const TOPSPIN_FIELD: &str = r#"(?m-u)((?:^|[ \t,])(?:NAME|USER|DU)[ \t]*=[ \t]*)([^,\t\r\n]*?)([ \t]*(?:[,\t]|\r?$))|^((?:NAME|USER|DU)[ \t]+)(\S[^\r\n]*?)([ \t]*\r?$)"#;
pub(super) const MASSHUNTER: &str = r#"(?-u)(<Value>)([^<]*)(</Value>)"#;
pub(super) const XML_PATH: &str = r#"(?-u)(>|=")([A-Za-z]:\\[^<"\r\n]*)(<|")"#;
pub(super) const UV_TXT: &str = r#"(?-u)\A([^\r\n]*\r?\n\d+,[ \t]*)([^\r\n,]*)(\r?\n)"#;
pub(super) const UV_XLS: &str = r#"(?m-u)^()([^\t\r\n]+)(\t)"#;
pub(super) const CHROMELEON: &str = r#"(?-u)((?:Name|Url|Filename|<UserName value)=")([^"]*)(")"#;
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
