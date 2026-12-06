//! Clean and verify one artifact while borrowing unchanged input buffers.
use super::{
    Error, Files, Format, PARSED, Value, Words, archive::unpack_as, binary, encodings, format_of,
    kept, kinds, names_pass, pack, place, read,
};
use crate::InstrumentError;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

pub const BINARY_MIN: usize = 6;
pub const NO_READER: &str = "no reader knows its files";
pub const UNPLACED: &str = "its reader gave a value where it does not sit";
pub const UNMASKED: &str = "its reader found values it could not mask";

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
    pub fn files(&self, files: &[(&str, &[u8])]) -> Result<Vec<CleanFile>, Error> {
        let reader = format(files)?;
        let members = unpack_as(files, reader.zipped()).map_err(reader_error)?;
        let raw = view(files, &members);
        let fields = raw
            .iter()
            .map(|(p, b)| read(reader.name, p, b))
            .collect::<Result<Vec<_>, _>>()
            .map_err(reader_error)?;
        let mut masked = Vec::with_capacity(raw.len());
        let mut verified = HashMap::new();
        let paths = files.iter().map(|&(p, _)| p).collect::<Vec<_>>();
        let mut taken: HashMap<_, Vec<Found>> = paths
            .iter()
            .zip(kinds(&paths))
            .filter_map(|(&p, k)| (k == Some(PARSED)).then_some((p, Vec::new())))
            .collect();
        for (&(p, b), fields) in raw.iter().zip(fields) {
            if fields.iter().all(|v| already_masked(v.value)) {
                verified.insert(p, b);
            }
            let mut found = Vec::new();
            masked.push(self.mask(p, b, fields, &mut found)?);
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

    fn mask<'a>(
        &self,
        path: &str,
        data: &'a [u8],
        fields: Vec<Value<'a>>,
        taken: &mut Vec<Found>,
    ) -> Result<Cow<'a, [u8]>, Error> {
        let mut out = Cow::Borrowed(data);
        let binary = binary(data);
        let scan_file = names_pass(path, data);
        if !scan_file && fields.is_empty() {
            return Ok(out);
        }
        let codecs: Vec<_> = encodings(path, data)
            .iter()
            .map(|&e| {
                self.0
                    .get(e)
                    .map(|words| (e, words))
                    .ok_or(Error::MissingEncoding(e))
            })
            .collect::<Result<_, _>>()?;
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
            if v.value.iter().all(|b| matches!(b, b'X' | 0)) {
                continue;
            }
            let starts = if let Some(at) = v.at {
                if !offsets.insert((at, v.value.len(), v.before, v.after, v.personal)) {
                    continue;
                }
                Cow::Borrowed(v.at.as_slice())
            } else {
                if !contexts.insert((v.before, v.value, v.after, v.personal)) {
                    continue;
                }
                let mut starts = Vec::new();
                let needle = [v.before, v.value, v.after].concat();
                let finder = memchr::memmem::Finder::new(&needle);
                let mut pos = 0;
                while let Some(at) = finder.find(&data[pos..]) {
                    starts.push(pos + at + v.before.len());
                    pos += at + 1;
                }
                Cow::Owned(starts)
            };
            let words = match_words(&codecs, v.value, binary, v.personal);
            for &start in starts.iter() {
                mask(&mut out.to_mut()[start..start + v.value.len()]);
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
        if scan_file {
            let kept = kept(path, data)?;
            for (e, matcher) in codecs {
                for (a, b) in matcher.ranges(&out, data, e, binary) {
                    if kept.iter().any(|&(s, t)| s < b && a < t) {
                        continue;
                    }
                    let value = out[a..b].to_vec();
                    taken.push(Found {
                        at: a,
                        word: Some((value.clone(), e)),
                        value,
                    });
                    mask(&mut out.to_mut()[a..b]);
                }
            }
        }
        Ok(out)
    }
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
        unmasked |= values.iter().any(|v| !already_masked(v.value));
    }
    if unmasked {
        return Err(Error::Refused(UNMASKED));
    }
    Ok(())
}

fn match_words<'a>(
    codecs: &[(&'static str, &Words)],
    value: &'a [u8],
    binary: bool,
    first_only: bool,
) -> Vec<(usize, &'a [u8], &'static str)> {
    let mut words = Vec::new();
    for &(e, matcher) in codecs {
        for (a, b) in matcher.ranges(value, value, e, binary) {
            words.push((a, &value[a..b], e));
            if first_only {
                return words;
            }
        }
    }
    words
}

fn mask(bytes: &mut [u8]) {
    for b in bytes {
        if *b != 0 {
            *b = b'X'
        }
    }
}

fn already_masked(value: &[u8]) -> bool {
    value.iter().all(|c| b"X\0 ".contains(c))
}
