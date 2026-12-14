use super::{
    Encoding, Error, Format, Located, Refusal, Role,
    archive::{Files, unpack_as},
    pack, place, read, reader, roles,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

/// A value that [`clean`] masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Byte offset in the file.
    pub at: usize,
    /// The value before masking.
    pub value: Vec<u8>,
}

/// The result of [`clean`] for one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanFile {
    /// Index of the file in the input.
    pub index: usize,
    /// Masked bytes. `None` when the file does not change.
    pub changed: Option<Vec<u8>>,
    /// Values that were masked.
    pub taken: Vec<Found>,
}

fn view<'a>(files: &[(&'a str, &'a [u8])], members: &'a [(String, Vec<u8>)]) -> Files<'a> {
    let mut all = files.to_vec();
    if !members.is_empty() {
        let mut indices: HashMap<_, _> = files
            .iter()
            .enumerate()
            .map(|(i, &(p, _))| (p, i))
            .collect();
        for (p, b) in members {
            let n = all.len();
            let i = *indices.entry(p).or_insert(n);
            if i == n {
                all.push((p, b))
            } else {
                all[i] = (p, b)
            }
        }
    }
    all
}

/// Masks the person fields of one instrument run.
///
/// `files` holds the path and bytes of each file of the run.
/// It masks known person fields only, such as user names.
/// It then reads each masked file again and refuses the copy when the readings change.
///
/// # Errors
///
/// Returns [`Error::Refused`] when it cannot give a safe masked copy.
pub fn clean(files: &[(&str, &[u8])]) -> Result<Vec<CleanFile>, Error> {
    let format = reader(files)?;
    let paths = files.iter().map(|&(p, _)| p).collect::<Vec<_>>();
    let members = unpack_as(files, format.zipped()).map_err(|e| e.refusal())?;
    let raw = view(files, &members);
    let fields = raw
        .iter()
        .map(|(p, b)| read(format, p, b))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.refusal())?;
    let mut masked = Vec::with_capacity(raw.len());
    let mut verified = HashMap::new();
    let mut taken: HashMap<_, Vec<Found>> = paths
        .iter()
        .zip(roles(&paths))
        .filter_map(|(&p, k)| (k == Some(Role::Parsed)).then_some((p, Vec::new())))
        .collect();
    for (&(p, b), fields) in raw.iter().zip(fields) {
        if fields.iter().all(|v| is_masked(v.value, v.encoding, true)) {
            verified.insert(p, b);
        }
        let mut found = Vec::new();
        let mut copy = mask_fields(b, fields, &mut found)?;
        if matches!(copy, Cow::Owned(_))
            && is_audit(p)
            && let Some(rehashed) = crate::bruker::rehash_audit(&copy)
        {
            copy = Cow::Owned(rehashed);
        }
        masked.push(copy);
        let (parent, offset) = place(p).unwrap_or((p, "0"));
        if !found.is_empty()
            && let Some(values) = taken.get_mut(parent)
        {
            let at: usize = offset.parse().map_err(|_| Refusal::Unplaced)?;
            for f in &mut found {
                f.at = f.at.checked_add(at).ok_or(Refusal::Unplaced)?;
            }
            values.extend(found);
        }
    }
    let to_pack: Files<'_> = raw
        .iter()
        .zip(&masked)
        .map(|(&(p, _), b)| (p, b.as_ref()))
        .collect();
    let packed = pack(&to_pack)?;
    let final_bytes: Files<'_> = packed.iter().map(|(p, b)| (*p, b.as_ref())).collect();
    if final_bytes.len() == files.len()
        && final_bytes
            .iter()
            .zip(files)
            .all(|(&(p, b), &(orig, raw))| p == orig && std::ptr::eq(raw, b))
    {
        if verified.len() != raw.len() {
            return Err(Refusal::Unmasked.into());
        }
    } else {
        verify_changed(format, &final_bytes, &verified)?;
    }

    let mut repacked: HashMap<_, _> = packed
        .into_iter()
        .filter_map(|(p, b)| match b {
            Cow::Owned(v) => Some((p.to_owned(), v)),
            Cow::Borrowed(_) => None,
        })
        .collect();
    let mut out = Vec::with_capacity(taken.len());
    for (index, (&(path, _), data)) in files.iter().zip(masked).enumerate() {
        if place(path).is_some() {
            continue;
        }
        let Some(taken) = taken.remove(path) else {
            continue;
        };
        let changed = repacked.remove(path).or(match data {
            Cow::Owned(v) => Some(v),
            Cow::Borrowed(_) => None,
        });
        out.push(CleanFile {
            index,
            changed,
            taken,
        });
    }
    Ok(out)
}

pub(super) fn is_audit(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with("audita.txt") || lower.ends_with("auditp.txt")
}

fn mask_fields<'a>(
    data: &'a [u8],
    fields: Vec<Located<'a>>,
    taken: &mut Vec<Found>,
) -> Result<Cow<'a, [u8]>, Error> {
    let mut out = Cow::Borrowed(data);
    let mut seen = HashSet::new();
    for v in fields {
        if let Some(at) = v.at
            && !data
                .get(at..at.saturating_add(v.value.len()))
                .is_some_and(|s| std::ptr::eq(s, v.value) || s == v.value)
        {
            return Err(Refusal::Unplaced.into());
        }
        if is_masked(v.value, v.encoding, false)
            || !seen.insert((
                v.at,
                v.before,
                v.value,
                v.after,
                super::mask_unit(v.encoding),
            ))
        {
            continue;
        }
        for start in v.starts(data) {
            mask(&mut out.to_mut()[start..start + v.value.len()], v.encoding);
            taken.push(Found {
                at: start,
                value: v.value.to_vec(),
            });
        }
    }
    Ok(out)
}

fn verify_changed(
    format: Format,
    final_bytes: &[(&str, &[u8])],
    verified: &HashMap<&str, &[u8]>,
) -> Result<(), Error> {
    let verifier = reader(final_bytes)?;
    let embedded = unpack_as(final_bytes, verifier.zipped()).map_err(|e| e.refusal())?;
    let mut unmasked = false;
    for (p, b) in view(final_bytes, &embedded) {
        if verifier == format
            && verified
                .get(p)
                .is_some_and(|&orig| std::ptr::eq(orig, b) || orig == b)
        {
            continue;
        }
        let values = read(verifier, p, b).map_err(|e| e.refusal())?;
        unmasked |= values.iter().any(|v| !is_masked(v.value, v.encoding, true));
    }
    if unmasked {
        return Err(Refusal::Unmasked.into());
    }
    Ok(())
}

pub(super) fn mask(bytes: &mut [u8], encoding: Encoding) {
    let rest = match super::mask_unit(encoding) {
        Some(x) => {
            let (pairs, rest) = bytes.as_chunks_mut::<2>();
            pairs
                .iter_mut()
                .filter(|p| **p != [0, 0])
                .for_each(|p| *p = x);
            rest
        }
        None => bytes,
    };
    rest.iter_mut().filter(|b| **b != 0).for_each(|b| *b = b'X');
}

fn is_masked(value: &[u8], encoding: Encoding, space: bool) -> bool {
    let unit = |c: u8| c == b'X' || c == 0 || (space && c == b' ');
    let Some(x) = super::mask_unit(encoding) else {
        return value.iter().all(|&c| unit(c));
    };
    let low = usize::from(x[1] == b'X');
    let (pairs, rest) = value.as_chunks::<2>();
    rest.is_empty() && pairs.iter().all(|p| unit(p[low]) && p[1 - low] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_mask_writes_ascii_x_units_and_never_u5858() {
        let mut le: Vec<u8> = "\u{4e59}\u{8148}\0A"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        mask(&mut le, Encoding::Utf16Le);
        assert_eq!(le, b"X\0X\0\0\0X\0");
        assert!(is_masked(&le, Encoding::Utf16Le, false));
        assert!(!is_masked(b"XX", Encoding::Utf16Le, true));

        let mut be: Vec<u8> = "\u{4e59}\u{8148}\0A"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        mask(&mut be, Encoding::Utf16Be);
        assert_eq!(be, b"\0X\0X\0\0\0X");
        assert!(is_masked(&be, Encoding::Utf16Be, false));
        assert!(!is_masked(b"XX", Encoding::Utf16Be, true));
    }
}
