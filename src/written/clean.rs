//! Clean and verify one artifact while borrowing unchanged input buffers.
use super::{
    Decoded, Error, Files, Format, MaskEncoding, PARSED, TEXT, Value, Words, archive::unpack_as,
    as_utf8, binary, compressed, encodings, format_of, kinds, pack, place, read, unkept, untyped,
};
use crate::InstrumentError;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

pub const NO_READER: &str = "no reader knows its files";
pub const UNPLACED: &str = "its reader gave a value where it does not sit";
pub const UNMASKED: &str = "its reader found values it could not mask";
/// A name the cleaner knows that sits outside every field its reader locates. The cleaner masks fields alone, never a
/// name wherever it turns up, which once changed a table's row number, so such a file is held until its reader
/// locates the field. A word of digits alone, such as a staff number, is not looked for, since it turns up in every
/// measurement.
pub const UNLOCATED: &str = "a name it knows sits outside every field its reader locates";

pub const DAMAGED: &str = "a compressed file it holds is damaged, so no reader can decompress it";
pub const UNREADABLE: &str = "its reader cannot read it";

pub struct Cleaner(pub HashMap<&'static str, Words>);

pub struct Found {
    pub at: usize,
    pub value: Vec<u8>,
    pub word: Option<(Vec<u8>, &'static str)>,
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

impl Cleaner {
    /// Each parsed file of an artifact with every field its reader locates masked, and each text file in UTF-8,
    /// decoded in the encoding its format declares (`as_utf8`), with the offsets of what it took out in the files
    /// given.
    pub fn files(&self, files: &[(&str, &[u8])]) -> Result<Vec<CleanFile>, Error> {
        let reader = format(files)?;
        let paths = files.iter().map(|&(p, _)| p).collect::<Vec<_>>();
        let decoded = files
            .iter()
            .zip(kinds(&paths))
            .map(|(&(p, b), k)| match k {
                Some(PARSED) if place(p).0 == p => as_utf8(reader, p, b),
                _ => Ok(None),
            })
            .collect::<Result<Vec<Option<Decoded>>, _>>()?;
        let files = &files
            .iter()
            .zip(&decoded)
            .map(|(&(p, b), d)| (p, d.as_ref().map_or(b, |d| d.utf8.as_slice())))
            .collect::<Vec<_>>();
        let decoded_at: HashMap<_, _> = paths
            .iter()
            .zip(&decoded)
            .filter_map(|(&p, d)| d.as_ref().map(|d| (p, d)))
            .collect();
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
            masked.push(self.mask(reader, p, b, fields, &mut found)?);
            if let Some(d) = decoded_at.get(p) {
                for f in &mut found {
                    f.at = d.file_offset(f.at);
                }
            }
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
            let changed = repacked
                .remove(path)
                .or(match data {
                    Cow::Owned(v) => Some(v),
                    Cow::Borrowed(_) => None,
                })
                .or_else(|| decoded[index].as_ref().map(|d| d.utf8.clone()));
            out.push(CleanFile {
                index,
                changed,
                taken,
            });
        }
        Ok(out)
    }

    fn mask<'a>(
        &self,
        reader: &Format,
        path: &str,
        data: &'a [u8],
        fields: Vec<Value<'a>>,
        taken: &mut Vec<Found>,
    ) -> Result<Cow<'a, [u8]>, Error> {
        let mut out = Cow::Borrowed(data);
        let binary = binary(data);
        let codecs = self.codecs(path, data)?;
        let mut offsets = HashSet::new();
        let mut contexts = HashSet::new();
        for v in fields {
            if let Some(at) = v.at
                && !data
                    .get(at..at.saturating_add(v.value.len()))
                    .is_some_and(|s| std::ptr::eq(s, v.value) || s == v.value)
            {
                return Err(Error::Refused(UNPLACED));
            }
            if is_masked(v.value, v.encoding, false) {
                continue;
            }
            let first = match v.at {
                Some(at) => {
                    offsets.insert((at, v.value.len(), v.before, v.after, v.personal, v.encoding))
                }
                None => contexts.insert((v.before, v.value, v.after, v.personal, v.encoding)),
            };
            if !first {
                continue;
            }
            let starts = v.starts(data);
            let words = match_words(&codecs, v.value, v.personal);
            for start in starts {
                mask(&mut out.to_mut()[start..start + v.value.len()], v.encoding);
                if v.personal {
                    taken.push(Found {
                        at: start,
                        value: v.value.to_vec(),
                        word: words.first().map(|&(_, w, e)| (w.to_vec(), e)),
                    });
                } else {
                    for &(at, w, e) in &words {
                        taken.push(Found {
                            at: start + at,
                            value: w.to_vec(),
                            word: Some((w.to_vec(), e)),
                        });
                    }
                }
            }
        }
        let lower = path.to_lowercase();
        let complete = reader.classify(&lower).is_some();
        let kept = super::kept(reader.name, path, data).map_err(reader_error)?;
        if let Some(cause) = kept.iter().find_map(|k| untyped(k, &out, complete)) {
            return Err(Error::Refused(cause));
        }
        let translated = if place(path).0 == path
            && reader.kind(&lower) == Some(PARSED)
            && reader.content(&lower) == Some(TEXT)
        {
            super::texts(reader.name, path, data)
                .map_err(reader_error)?
                .into_iter()
                .map(|(a, b, _)| (a, b))
                .collect()
        } else {
            Vec::new()
        };
        if let Some(found) = unkept(&self.0, &kept, data, &out, &translated)?.first() {
            return Err(Error::Refused(found.cause));
        }
        if !complete
            && !zipped(reader, path, data)
            && Self::holds(&codecs, &out, data, binary, &compressed(path, data)?)
        {
            return Err(Error::Refused(UNLOCATED));
        }
        Ok(out)
    }

    fn codecs(&self, path: &str, data: &[u8]) -> Result<Vec<(&'static str, &Words)>, Error> {
        encodings(path, data)
            .iter()
            .map(|&e| {
                self.0
                    .get(e)
                    .map(|words| (e, words))
                    .ok_or(Error::MissingEncoding(e))
            })
            .collect()
    }

    /// Whether `out`, the bytes a file ships, masked from `data`, holds a word, in any of its encodings, outside the
    /// compressed streams a file holds, which it reads as files of their own (`compressed`). A word of digits alone is not looked for,
    /// since it turns up in every measurement.
    fn holds(
        codecs: &[(&'static str, &Words)],
        out: &[u8],
        data: &[u8],
        binary: bool,
        skip: &[(usize, usize)],
    ) -> bool {
        codecs.iter().any(|&(e, matcher)| {
            matcher
                .ranges(out, data, e, binary)
                .into_iter()
                .any(|(a, b)| {
                    !skip.iter().any(|&(s, t)| s < b && a < t)
                        && !out[a..b].iter().all(|c| c.is_ascii_digit() || *c == 0)
                })
        })
    }
}

/// Whether `data`, the file at `path`, is a zip archive whose members `format`'s reader reads (`Format::zipped`),
/// which are scanned in its stead, since its own bytes hold them as the lab wrote them. A file named like one that is
/// no zip is scanned itself.
fn zipped(format: &Format, path: &str, data: &[u8]) -> bool {
    data.starts_with(b"PK")
        && format
            .zipped()
            .is_some_and(|z| z.is_match(&path.to_lowercase()))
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

/// Each word a value of a field holds, which it is read as text for, whatever file it sits in.
fn match_words<'a>(
    codecs: &[(&'static str, &Words)],
    value: &'a [u8],
    first_only: bool,
) -> Vec<(usize, &'a [u8], &'static str)> {
    let mut words = Vec::new();
    for &(e, matcher) in codecs {
        for (a, b) in matcher.ranges(value, value, e, false) {
            words.push((a, &value[a..b], e));
            if first_only {
                return words;
            }
        }
    }
    words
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
        let mut le: Vec<u8> = "乙腈\0A"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        mask(&mut le, MaskEncoding::Utf16Le);
        assert_eq!(le, b"X\0X\0\0\0X\0");
        assert!(is_masked(&le, MaskEncoding::Utf16Le, false));
        assert!(!is_masked(b"XX", MaskEncoding::Utf16Le, true));

        let mut be: Vec<u8> = "乙腈\0A"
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
