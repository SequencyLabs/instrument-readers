mod in_manuals;
mod rest;
mod shape_prefixed;

pub use in_manuals::KEYS_IN_MANUALS;
pub use rest::REST_KEYS;
pub use shape_prefixed::SHAPE_PREFIXED_KEYS;

pub const KNOWN_JCAMP_KEYS: [&[&str]; 3] = [KEYS_IN_MANUALS, SHAPE_PREFIXED_KEYS, REST_KEYS];

#[must_use]
pub fn is_known_jcamp_key(key: &str) -> bool {
    KNOWN_JCAMP_KEYS
        .iter()
        .any(|keys| keys.binary_search(&key).is_ok())
        || is_numbered_key(key, "USER")
        || is_numbered_key(key, "USERA")
        || is_numbered_key(key, "USERP")
        || is_numbered_key(key, "NAME")
        || is_numbered_key(key, "DATPATH")
        || is_numbered_key(key, "DU")
        || is_numbered_key(key, "MULTDISP")
        || is_numbered_key(key, "PramPPowNucW")
}

fn is_numbered_key(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_list_is_sorted_and_no_name_is_in_two() {
        let mut all = Vec::new();
        for keys in KNOWN_JCAMP_KEYS {
            assert!(keys.windows(2).all(|w| w[0] < w[1]));
            all.extend_from_slice(keys);
        }
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
