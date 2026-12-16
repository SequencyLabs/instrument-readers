pub(super) const CHROMELEON: &str = r#"(?-u)((?:Name|Url|Filename|<UserName value)=")([^"]*)(")"#;
pub(super) const PERSONAL: &str = r#"(?i-u)user|operator|owner|creator|login|submitter|analyst|(?:\b|_)sign(?:ed|er|ature)|(?-i:[a-z]Sign(?:ed|er|ature))"#;
pub(super) const MFX_FILE: &str =
    r#"(?-u)(<File Path=")([^"]+)(" IdentifierAlgorithm="MD5" Identifier=")([0-9a-fA-F]{32})(")"#;
pub(super) const ANDI: &[&[u8]] = &[b"operator_name", b"dataset_owner"];
