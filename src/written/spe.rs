//! A UV quantitation file (`.spe`, `.sp2`, `.sp3`, `.sp4`): a header of 1,050 bytes, then a record of 525 bytes for
//! each measurement. Each holds Pascal strings of 20 characters at most, a length byte then the text, in slots of 21
//! bytes, and an operator's login after them. A record keeps its operator with no length byte, ended by a NUL.
use super::Error;
use std::ops::Range;

pub const HEADER: usize = 1050;
pub const RECORD: usize = 525;
/// The slots of a header or a record that hold its date, its numbers and its units, by their offsets.
const SLOTS: [usize; 7] = [0, 21, 42, 63, 84, 105, 126];
/// Where a record's sample name sits.
const SAMPLE: usize = 21;
/// Where the operator's login sits, after its length byte in the header.
const OPERATOR: usize = 337;
const SLOT: usize = 21;

/// Where each value a person types sits: the operator's login in the header and in each record, and each record's
/// sample name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spe {
    pub operators: Vec<Range<usize>>,
    pub samples: Vec<Range<usize>>,
}

fn invalid(what: &str) -> Error {
    Error::Invalid(format!("a UV quantitation file {what}"))
}

/// The length a Pascal slot at `at` gives, refusing one longer than its slot.
fn pascal(data: &[u8], at: usize) -> Result<usize, Error> {
    let len = usize::from(data[at]);
    if len >= SLOT {
        return Err(invalid(&format!(
            "gives {len} characters in the slot at byte {at}"
        )));
    }
    Ok(len)
}

/// Read the layout of `data`, refusing a file that is not a header and whole records, or whose slots overrun.
pub fn read(data: &[u8]) -> Result<Spe, Error> {
    if data.len() < HEADER || !data.len().is_multiple_of(RECORD) {
        return Err(invalid(&format!(
            "of {} bytes is not a header and whole records",
            data.len()
        )));
    }
    for &s in &SLOTS {
        pascal(data, s)?;
    }
    let mut operators = Vec::new();
    let len = pascal(data, OPERATOR - 1)?;
    if len > 0 && !data[OPERATOR..OPERATOR + len].contains(&0) {
        operators.push(OPERATOR..OPERATOR + len);
    }
    let mut samples = Vec::new();
    for at in (HEADER..data.len()).step_by(RECORD) {
        for &s in &SLOTS {
            pascal(data, at + s)?;
        }
        let field = &data[at + SAMPLE..at + SAMPLE + SLOT];
        let len = usize::from(field[0]);
        if len == 0 || field[1..=len].contains(&0) || field[len + 1..].iter().any(|&b| b != 0) {
            return Err(invalid(&format!(
                "has no sample name at byte {}",
                at + SAMPLE
            )));
        }
        samples.push(at + SAMPLE + 1..at + SAMPLE + 1 + len);
        let login = &data[at + OPERATOR..at + OPERATOR + SLOT];
        let end = login.iter().position(|&b| b == 0).unwrap_or(SLOT);
        operators.push(at + OPERATOR..at + OPERATOR + end);
    }
    Ok(Spe { operators, samples })
}

/// What the file measures: every byte but the values a person types (`read`), so a mask written anywhere else, or a
/// slot it moved, changes it.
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
        moved[HEADER + 42 + 1] = b'X';
        assert_ne!(measured(&moved).unwrap(), measured(&data).unwrap());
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
