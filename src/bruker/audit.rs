//! The MD5 a TopSpin audit trail (`audita.txt`, `auditp.txt`) gives itself, on the line after `$$ hash MD5`, as 16
//! hex bytes separated by spaces. It is the MD5 of every byte before the `##END=` line, with each CRLF read as LF, so
//! masking a person field in an entry changes it.
use md5::Digest;

const LABEL: &[u8] = b"$$ hash MD5";
const HEX: usize = 16 * 3 - 1;

/// Where the audit hash of `data` sits, and where the bytes it hashes end (the `##END=` line), or None when `data`
/// has no audit hash, or no `##END=` line before it.
#[must_use]
pub fn audit_hash(data: &[u8]) -> Option<(std::ops::Range<usize>, usize)> {
    let label = find(data, LABEL)?;
    let end = data[..label].windows(6).rposition(|w| w == b"##END=")?;
    let line = label + LABEL.len();
    let start = line
        + data[line..]
            .iter()
            .position(|&b| b != b'\r' && b != b'\n')?
        + 3;
    if data.get(start - 3..start)? != b"$$ " {
        return None;
    }
    let hex = data.get(start..start + HEX)?;
    hex.iter()
        .enumerate()
        .all(|(i, &b)| {
            if i % 3 == 2 {
                b == b' '
            } else {
                b.is_ascii_hexdigit()
            }
        })
        .then_some((start..start + HEX, end))
}

/// `data` with its audit hash made that of its bytes as they are now, such as once a person field in it is masked:
/// the same length, in the hash's own case. None when `data` has no audit hash (`audit_hash`).
#[must_use]
pub fn rehash_audit(data: &[u8]) -> Option<Vec<u8>> {
    let (span, end) = audit_hash(data)?;
    let hex = &data[span.clone()];
    let lower = hex.iter().any(u8::is_ascii_lowercase);
    let mut body = Vec::with_capacity(end);
    for (i, &b) in data[..end].iter().enumerate() {
        if !(b == b'\r' && data.get(i + 1) == Some(&b'\n')) {
            body.push(b);
        }
    }
    let text = md5::Md5::digest(&body)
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
    out[span].copy_from_slice(text.as_bytes());
    Some(out)
}

fn find(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).position(|w| w == needle)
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
