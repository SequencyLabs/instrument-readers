use std::ops::Range;

use md5::Digest;

use crate::bruker::jcamp::is_md5_spaced_hex;

const LABEL: &[u8] = b"$$ hash MD5";
const HEX: usize = 16 * 3 - 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuditHash {
    pub hashed: Range<usize>,
    pub digest: Range<usize>,
}

#[must_use]
pub(crate) fn audit_hash(data: &[u8]) -> Option<AuditHash> {
    let label = memchr::memmem::find(data, LABEL)?;
    let end = memchr::memmem::rfind(&data[..label], b"##END=")?;
    let line = label + LABEL.len();
    let start = line
        + data[line..]
            .iter()
            .position(|&b| b != b'\r' && b != b'\n')?
        + 3;
    let digest = start..start + HEX;
    (data.get(start - 3..start)? == b"$$ " && is_md5_spaced_hex(data.get(digest.clone())?))
        .then_some(AuditHash {
            hashed: 0..end,
            digest,
        })
}

#[must_use]
pub(crate) fn rehash_audit(data: &[u8]) -> Option<Vec<u8>> {
    let AuditHash { hashed, digest } = audit_hash(data)?;
    let lower = data[digest.clone()].iter().any(u8::is_ascii_lowercase);
    let body = &data[hashed];
    let lf: Vec<u8> = body
        .iter()
        .enumerate()
        .filter(|&(i, &b)| !(b == b'\r' && body.get(i + 1) == Some(&b'\n')))
        .map(|(_, &b)| b)
        .collect();
    let text = md5::Md5::digest(&lf)
        .iter()
        .map(|b| {
            if lower {
                format!("{b:02x}")
            } else {
                format!("{b:02X}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = data.to_vec();
    out[digest].copy_from_slice(text.as_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "##TITLE= Audit trail, TopSpin 4.1.4\n##AUDIT TRAIL=  $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n(   1,<2025-01-01 10:00:00.000 +0800>,<zhangsan>,<HOST1>,<go>,<TOPSPIN 4.1.4>,\n      <created by zg>)\n";

    fn audit(body: &str, eol: &str) -> Vec<u8> {
        let body = body.replace('\n', eol);
        let digest = md5::Md5::digest(body.replace("\r\n", "\n").as_bytes());
        let hex: Vec<String> = digest.iter().map(|b| format!("{b:02X}")).collect();
        format!(
            "{body}##END={eol}{eol}$$ hash MD5{eol}$$ {}{eol}",
            hex.join(" ")
        )
        .into_bytes()
    }

    #[test]
    fn a_masked_who_gets_the_hash_topspin_would_write() {
        for eol in ["\n", "\r\n"] {
            let lab = audit(BODY, eol);
            assert_eq!(rehash_audit(&lab), Some(lab.clone()));
            let masked = audit(&BODY.replace("zhangsan", "XXXXXXXX"), eol);
            let stale = String::from_utf8(lab)
                .unwrap_or_default()
                .replace("zhangsan", "XXXXXXXX")
                .into_bytes();
            assert_ne!(stale, masked);
            assert_eq!(rehash_audit(&stale), Some(masked));
        }
    }

    #[test]
    fn a_file_with_no_hash_gives_none() {
        assert!(rehash_audit(b"##TITLE= Audit trail\n##END=\n").is_none());
    }
}
