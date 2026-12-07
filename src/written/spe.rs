//! By-field cleaning adapter for UV quantitation files (`.spe`, `.sp2`, `.sp3`, `.sp4`), backed
//! by the byte-complete [`crate::uvspe`] parser.
use super::Error;
use crate::uvspe;
use std::ops::Range;

pub const HEADER: usize = uvspe::HEADER_LEN;
pub const RECORD: usize = uvspe::RECORD_LEN;

/// Where each value a person types sits: personal operator fields (`operators`) and lab-typed
/// sample names, descriptions, and stale buffer copies (`samples`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spe {
    pub operators: Vec<Range<usize>>,
    pub samples: Vec<Range<usize>>,
}

/// Reads the full byte-complete layout of `data`, refusing any truncated file, overrun Pascal slot,
/// non-zero unused slot, or malformed numeric/date field.
pub fn read(data: &[u8]) -> Result<Spe, Error> {
    let doc = uvspe::parse_document(data)?;
    let fields = uvspe::select_fields_to_mask(data, &doc);
    let mut operators = Vec::new();
    let mut samples = Vec::new();
    for f in fields {
        if f.personal {
            operators.push(f.start..f.end);
        } else {
            samples.push(f.start..f.end);
        }
    }
    Ok(Spe { operators, samples })
}

/// What the file measures: every byte except the maskable fields (`read`), so a mask written
/// anywhere else, or a slot it moved, changes it.
pub fn measured(data: &[u8]) -> Result<Vec<u8>, Error> {
    let spe = read(data)?;
    let mut typed: Vec<_> = spe.operators.iter().chain(&spe.samples).cloned().collect();
    typed.sort_by_key(|r| r.start);
    let mut out = Vec::with_capacity(data.len());
    let mut at = 0;
    for r in typed {
        out.extend(&data[at..r.start.max(at)]);
        out.extend((r.start..r.end).map(|_| 0));
        at = at.max(r.end);
    }
    out.extend(&data[at..]);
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
    fn a_file_gives_its_operators_and_sample_names_and_measures_the_rest() {
        let data = spe(b"wangwu", &[b"TBP-1", b"TBP-2"]);
        let found = read(&data).unwrap();
        let typed: Vec<_> = found.operators.iter().map(|r| &data[r.clone()]).collect();
        assert_eq!(typed, [&b"wangwu"[..]; 3]);
        assert_eq!(
            found
                .samples
                .iter()
                .map(|r| &data[r.clone()])
                .collect::<Vec<_>>(),
            [b"TBP-1", b"TBP-2"]
        );
        let mut masked = data.clone();
        for r in found.operators.iter().chain(&found.samples) {
            masked[r.clone()].fill(b'X');
        }
        assert_eq!(measured(&masked).unwrap(), measured(&data).unwrap());
        let mut moved = data.clone();
        moved[HEADER + 42 + 1] = b'1';
        assert_ne!(measured(&moved).unwrap(), measured(&data).unwrap());
        let mut corrupt = data.clone();
        corrupt[HEADER + 42 + 1] = b'X';
        assert!(read(&corrupt).is_err());
    }

    #[test]
    fn a_missing_sample_name_reads_without_refusal_and_masks_stale_tail() {
        let mut data = spe(b"wangwu", &[b""]);
        let sample_slot = HEADER + SLOT;
        data[sample_slot] = 1;
        data[sample_slot + 1..sample_slot + 7].copy_from_slice(b" B-ACN");
        let found = read(&data).unwrap();
        assert_eq!(
            found
                .samples
                .iter()
                .map(|r| &data[r.clone()])
                .collect::<Vec<_>>(),
            [b"B-ACN"]
        );
    }

    #[test]
    fn a_file_of_a_part_record_or_an_overrun_slot_is_refused() {
        let data = spe(b"wangwu", &[b"TBP-1"]);
        assert!(read(&data[..data.len() - 1]).is_err());
        let mut long = data.clone();
        long[HEADER + 63] = 30;
        assert!(read(&long).is_err());
    }
}
