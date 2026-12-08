pub(super) const CHROMELEON: &str = r#"(?-u)((?:Name|Url|Filename|<UserName value)=")([^"]*)(")"#;
/// Whether the bytes before a field name a person: a user, an operator, an owner and the like, or a signer, a
/// signature or what a person signed. `sign` starts a word or a camel-case part, so a "Signal" or a "Designer" is not
/// one.
pub(super) const PERSONAL: &str = r#"(?i-u)user|operator|owner|creator|login|submitter|analyst|(?:\b|_)sign(?:ed|er|ature)|(?-i:[a-z]Sign(?:ed|er|ature))"#;
pub(super) const MFX_FILE: &str =
    r#"(?-u)(<File Path=")([^"]+)(" IdentifierAlgorithm="MD5" Identifier=")([0-9a-fA-F]{32})(")"#;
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

#[cfg(test)]
mod tests {
    use super::PERSONAL;

    #[test]
    fn a_signer_or_a_signature_names_a_person_and_a_signal_or_a_design_does_not() {
        let personal = regex::bytes::Regex::new(PERSONAL).unwrap_or_else(|e| panic!("{e}"));
        for named in [
            "Signer=",
            "signature: ",
            "SignedBy=\"",
            "ReviewSigner",
            "approval_signature",
            "Operator Name: ",
        ] {
            assert!(personal.is_match(named.as_bytes()), "{named}");
        }
        for unnamed in [
            "Signal Name: ",
            "SIGNAL",
            "Design=",
            "Designer=",
            "signal_id",
        ] {
            assert!(!personal.is_match(unnamed.as_bytes()), "{unnamed}");
        }
    }
}
