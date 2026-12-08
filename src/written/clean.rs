//! Mask the person fields of one artifact's files in place, borrowing unchanged input buffers.
//!
//! Each file's reader locates its person fields (`read`), such as an operator, a user or a login. The cleaner writes
//! an X over each, in the field's own encoding, so the file keeps its length and stays readable, then reads the files
//! it changed again and refuses them when a person field is left (`UNMASKED`). Nothing else in a file is looked at or
//! masked: a name or Chinese anywhere else ships as the lab wrote it.
use super::{
    Error, Files, Format, MaskEncoding, PARSED, Value, archive::unpack_as, format_of, kinds, pack,
    place, read,
};
use crate::InstrumentError;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

pub const NO_READER: &str = "no reader knows its files";
pub const UNPLACED: &str = "its reader gave a value where it does not sit";
pub const UNMASKED: &str = "its reader found values it could not mask";
pub const DAMAGED: &str = "a compressed file it holds is damaged, so no reader can decompress it";
pub const UNREADABLE: &str = "its reader cannot read it";

/// A person field masking took out of a file: at byte `at`, the bytes `value`.
pub struct Found {
    pub at: usize,
    pub value: Vec<u8>,
}

pub struct CleanFile {
    pub index: usize,
    /// None reuses the original immutable Python bytes.
    pub changed: Option<Vec<u8>>,
    pub taken: Vec<Found>,
}

fn format(files: &[(&str, &[u8])]) -> Result<&'static Format, Error> {
    format_of(&files.iter().map(|&(p, b)| (p, Some(b))).collect::<Vec<_>>())
        .ok_or(Error::Refused(NO_READER))
}

fn reader_error(error: Error) -> Error {
    match error {
        Error::Refused(_) => error,
        Error::Instrument(InstrumentError::CorruptStream(_)) => Error::Refused(DAMAGED),
        _ => Error::Refused(UNREADABLE),
    }
}

/// As with a Python dict union, a member replaces a colliding input path in place.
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

/// Each parsed file of an artifact with every person field its reader locates masked in place, in the file's own
/// encoding, with the offsets of what it took out.
pub fn clean(files: &[(&str, &[u8])]) -> Result<Vec<CleanFile>, Error> {
    let reader = format(files)?;
    let paths = files.iter().map(|&(p, _)| p).collect::<Vec<_>>();
    let members = unpack_as(files, reader.zipped()).map_err(reader_error)?;
    let raw = view(files, &members);
    let fields = raw
        .iter()
        .map(|(p, b)| read(reader.name, p, b))
        .collect::<Result<Vec<_>, _>>()
        .map_err(reader_error)?;
    let mut masked = Vec::with_capacity(raw.len());
    let mut verified = HashMap::new();
    let mut taken: HashMap<_, Vec<Found>> = paths
        .iter()
        .zip(kinds(&paths))
        .filter_map(|(&p, k)| (k == Some(PARSED)).then_some((p, Vec::new())))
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
        let (parent, offset) = place(p);
        if !found.is_empty()
            && let Some(values) = taken.get_mut(parent)
        {
            let at: usize = offset
                .parse()
                .map_err(|_| Error::Invalid("member offset is too large".into()))?;
            for f in &mut found {
                f.at =
                    f.at.checked_add(at)
                        .ok_or_else(|| Error::Invalid("member offset overflow".into()))?;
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
            return Err(Error::Refused(UNMASKED));
        }
    } else {
        verify_changed(reader, &final_bytes, &verified)?;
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
        if place(path).0 != path {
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

/// Whether `path` is a TopSpin audit trail, whose hash of itself the cleaner writes again once it masks a person
/// field in it (`bruker::rehash_audit`).
pub(super) fn is_audit(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with("audita.txt") || lower.ends_with("auditp.txt")
}

/// `data` with each of `fields` masked, each where it sits, and what it took out of a person's.
fn mask_fields<'a>(
    data: &'a [u8],
    fields: Vec<Value<'a>>,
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
            return Err(Error::Refused(UNPLACED));
        }
        if is_masked(v.value, v.encoding, false)
            || !seen.insert((v.at, v.before, v.value, v.after, v.encoding))
        {
            continue;
        }
        for start in v.starts(data) {
            mask(&mut out.to_mut()[start..start + v.value.len()], v.encoding);
            if v.encoding != MaskEncoding::Zero {
                taken.push(Found {
                    at: start,
                    value: v.value.to_vec(),
                });
            }
        }
    }
    Ok(out)
}

/// Verify the packed bytes, including rewritten checksums and compressed slots.
fn verify_changed(
    reader: &Format,
    final_bytes: &[(&str, &[u8])],
    verified: &HashMap<&str, &[u8]>,
) -> Result<(), Error> {
    let verifier = format(final_bytes)?;
    let embedded = unpack_as(final_bytes, verifier.zipped()).map_err(reader_error)?;
    let mut unmasked = false;
    for (p, b) in view(final_bytes, &embedded) {
        if verifier.name == reader.name
            && verified
                .get(p)
                .is_some_and(|&orig| std::ptr::eq(orig, b) || orig == b)
        {
            continue;
        }
        let values = read(verifier.name, p, b).map_err(reader_error)?;
        unmasked |= values.iter().any(|v| !is_masked(v.value, v.encoding, true));
    }
    if unmasked {
        return Err(Error::Refused(UNMASKED));
    }
    Ok(())
}

/// Overwrites `bytes` with `'X'` placeholders in `encoding`, so UTF-16 code units become ASCII
/// `'X'` (`58 00` in UTF-16LE, `00 58` in UTF-16BE) and never `58 58` (U+5858), and opaque streams
/// or slack areas (`MaskEncoding::Zero`) are zeroed.
pub(super) fn mask(bytes: &mut [u8], encoding: MaskEncoding) {
    if encoding == MaskEncoding::Zero {
        bytes.fill(0);
        return;
    }
    let rest = match encoding.x() {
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

/// Whether `value` holds only mask placeholders in `encoding` (`X` or NUL, and a space when `space`), as the cleaner
/// writes them (`mask`).
fn is_masked(value: &[u8], encoding: MaskEncoding, space: bool) -> bool {
    if encoding == MaskEncoding::Zero {
        return value.iter().all(|&c| c == 0);
    }
    let unit = |c: u8| c == b'X' || c == 0 || (space && c == b' ');
    let Some(x) = encoding.x() else {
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
        mask(&mut le, MaskEncoding::Utf16Le);
        assert_eq!(le, b"X\0X\0\0\0X\0");
        assert!(is_masked(&le, MaskEncoding::Utf16Le, false));
        assert!(!is_masked(b"XX", MaskEncoding::Utf16Le, true));

        let mut be: Vec<u8> = "\u{4e59}\u{8148}\0A"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        mask(&mut be, MaskEncoding::Utf16Be);
        assert_eq!(be, b"\0X\0X\0\0\0X");
        assert!(is_masked(&be, MaskEncoding::Utf16Be, false));
        assert!(!is_masked(b"XX", MaskEncoding::Utf16Be, true));

        let mut opaque = b"\x01\x59\x4e\x02\xab".to_vec();
        mask(&mut opaque, MaskEncoding::Zero);
        assert_eq!(opaque, [0u8; 5]);
        assert!(is_masked(&opaque, MaskEncoding::Zero, false));
        assert!(!is_masked(b"XX", MaskEncoding::Zero, true));
    }
}
