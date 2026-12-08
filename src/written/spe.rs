//! The person fields of UV quantitation files (`.spe`, `.sp2`, `.sp3`, `.sp4`), read through the
//! [`crate::uvspe`] parser.
use super::Error;
use crate::uvspe;
use std::ops::Range;

pub const HEADER: usize = uvspe::HEADER_LEN;
pub const RECORD: usize = uvspe::RECORD_LEN;

/// Where each operator, a person field, sits in `data`, read through the [`crate::uvspe`] parser,
/// which refuses a truncated file, an overrun Pascal slot, a non-zero unused slot, or a malformed
/// numeric or date field. Sample names and descriptions are not person fields, so the cleaner
/// leaves them as the lab wrote them.
pub fn operators(data: &[u8]) -> Result<Vec<Range<usize>>, Error> {
    let doc = uvspe::parse_document(data)?;
    Ok(uvspe::select_fields_to_mask(data, &doc)
        .into_iter()
        .filter(|f| f.personal)
        .map(|f| f.start..f.end)
        .collect())
}

/// What the file measures: every byte except its operators (`operators`), so a mask written
/// anywhere else, or a slot it moved, changes it.
pub fn measured(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = data.to_vec();
    for r in operators(data)? {
        out[r].fill(0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOT: usize = uvspe::SLOT_LEN;
    const OPERATOR: usize = 337;

    fn slot(text: &[u8]) -> Vec<u8> {
        let mut s = vec![text.len() as u8];
        s.extend(text);
        s.resize(SLOT, 0);
        s
    }

    pub(crate) fn spe(operator: &[u8], samples: &[&[u8]]) -> Vec<u8> {
        let mut d = [
            slot(b"2025-06-18"),
            slot(b"0"),
            slot(b"0"),
            slot(b"10"),
            slot(b"2640"),
            slot(b"ug/l"),
        ]
        .concat();
        d.resize(OPERATOR - 1, 0);
        d.extend(slot(operator));
        d.resize(HEADER, 0);
        for (i, s) in samples.iter().enumerate() {
            let at = d.len();
            d.extend(slot(format!("{}", i + 1).as_bytes()));
            d.extend(slot(s));
            d.extend(slot(b"0.4309"));
            d.extend(slot(b"264.0"));
            d.resize(at + OPERATOR, 0);
            d.extend(operator);
            d.resize(at + RECORD, 0);
        }
        d
    }

    #[test]
    fn a_file_gives_its_operators_and_measures_the_rest() {
        let data = spe(b"wangwu", &[b"TBP-1", b"TBP-2"]);
        let found = operators(&data).unwrap();
        let typed: Vec<_> = found.iter().map(|r| &data[r.clone()]).collect();
        assert_eq!(typed, [&b"wangwu"[..]; 3]);
        let mut masked = data.clone();
        for r in &found {
            masked[r.clone()].fill(b'X');
        }
        assert_eq!(measured(&masked).unwrap(), measured(&data).unwrap());
        let mut renamed = data.clone();
        renamed[HEADER + SLOT + 1] = b'X';
        assert_ne!(measured(&renamed).unwrap(), measured(&data).unwrap());
        let mut moved = data.clone();
        moved[HEADER + 42 + 1] = b'1';
        assert_ne!(measured(&moved).unwrap(), measured(&data).unwrap());
        let mut corrupt = data.clone();
        corrupt[HEADER + 42 + 1] = b'X';
        assert!(operators(&corrupt).is_err());
    }

    #[test]
    fn a_file_of_a_part_record_or_an_overrun_slot_is_refused() {
        let data = spe(b"wangwu", &[b"TBP-1"]);
        assert!(operators(&data[..data.len() - 1]).is_err());
        let mut long = data.clone();
        long[HEADER + 63] = 30;
        assert!(operators(&long).is_err());
    }
}
