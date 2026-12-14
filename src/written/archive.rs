use super::{Error, Refusal, patterns::MFX_FILE, place, reader};
use crate::{Kind, VendorFormat, deflate, mnova, zip_archive::ZipArchive};
use std::borrow::Cow;
use std::collections::HashMap;

pub(super) fn is_mnova(path: &str, data: &[u8]) -> bool {
    data.starts_with(crate::detect::MNOVA_MAGIC) && path.to_lowercase().ends_with(".mnova")
}
pub(crate) fn compressed(path: &str, data: &[u8]) -> Result<Vec<(usize, usize)>, Error> {
    if !is_mnova(path, data) {
        return Ok(vec![]);
    }
    mnova::parse_embedded(data)?
        .into_iter()
        .map(|e| {
            e.start
                .checked_sub(8)
                .map(|frame| (frame, e.end))
                .ok_or_else(|| {
                    crate::Error::invalid(
                        VendorFormat::MestReNova,
                        Kind::malformed("no qCompress frame before a compressed stream"),
                    )
                    .at(e.start)
                    .into()
                })
        })
        .collect()
}
pub(super) type Files<'a> = Vec<(&'a str, &'a [u8])>;
type Packed<'a> = Vec<(&'a str, Cow<'a, [u8]>)>;
fn zip_pattern(files: &[(&str, &[u8])]) -> Option<&'static regex::Regex> {
    reader(files).ok()?.zipped()
}

/// Extracts the members of MestReNova documents and OpenLab zip files.
///
/// Each member path is `archive!offset/name`.
///
/// # Errors
///
/// Returns [`Error`] when an archive is damaged or two members have the same path.
pub fn unpack(files: &[(&str, &[u8])]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    unpack_as(files, zip_pattern(files))
}

pub(super) fn unpack_as(
    files: &[(&str, &[u8])],
    zipped: Option<&regex::Regex>,
) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let mut out = Vec::new();
    for &(path, data) in files {
        let mut at = data.len();
        if is_mnova(path, data) {
            for entry in mnova::parse_embedded(data)? {
                let key = format!("{path}!{at}/{}", entry.name);
                at += entry.text.len();
                out.push((key, entry.text));
            }
        }
        if zipped.is_some_and(|r| r.is_match(&path.to_lowercase())) {
            let archive = ZipArchive::parse(data, VendorFormat::OpenLabDx)?;
            for member in archive.members() {
                let m = member?;
                let key = format!("{path}!{at}/{}", m.name);
                at += m.data.len();
                out.push((key, m.data.into_owned()));
            }
        }
    }
    let mut keys: Vec<&str> = out.iter().map(|(key, _)| key.as_str()).collect();
    keys.sort_unstable();
    if keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Refusal::Unreadable.into());
    }
    Ok(out)
}

fn member<'a>(
    files: &HashMap<&str, &'a [u8]>,
    path: &str,
    at: usize,
    name: &str,
) -> Result<&'a [u8], Error> {
    let key = format!("{path}!{at}/{name}");
    files
        .get(key.as_str())
        .copied()
        .ok_or(Error::MissingMember(key))
}

fn rezip<'a>(
    path: &str,
    data: &'a [u8],
    files: &HashMap<&str, &[u8]>,
) -> Result<Cow<'a, [u8]>, Error> {
    use sha1::Digest;
    let archive = ZipArchive::parse(data, VendorFormat::OpenLabDx)?;
    let mut at = data.len();
    let mut members = HashMap::new();
    let mut old = HashMap::new();
    let mut slots = Vec::new();
    for item in archive.members() {
        let m = item?;
        let new = member(files, path, at, m.name)?;
        members.insert(m.name, Cow::Borrowed(new));
        old.insert(m.name, slots.len());
        at += m.data.len();
        slots.push(m);
    }
    let checksums: Vec<_> = members
        .keys()
        .filter_map(|&name| {
            let sibling = name.strip_suffix(".chk")?;
            let new = members.get(sibling)?;
            (slots[*old.get(sibling)?].data != *new)
                .then(|| (name, Cow::Owned(sha1::Sha1::digest(new).to_vec())))
        })
        .collect();
    members.extend(checksums);
    let mut result = Cow::Borrowed(data);
    for m in &slots {
        let new = &members[m.name];
        if new != &slots[old[m.name]].data {
            if m.descriptor {
                return Err(Refusal::NoSlot.into());
            }
            let stored = match m.method {
                0 if new.len() == m.slot.len() => Some(Cow::Borrowed(new.as_ref())),
                8 => deflate::raw(new, m.slot.len()).map(Cow::Owned),
                _ => None,
            }
            .ok_or(Refusal::NoSlot)?;
            let out = result.to_mut();
            out[m.slot.clone()].copy_from_slice(&stored);
            let crc = crc32fast::hash(new).to_le_bytes();
            for pos in [m.local_crc, m.central_crc] {
                out[pos..pos + 4].copy_from_slice(&crc);
            }
        }
    }
    Ok(result)
}

/// Puts changed members back into their archives. It is the inverse of [`unpack`].
///
/// It updates the checksums that the archive holds.
///
/// # Errors
///
/// Returns [`Error`] when a member no longer fits its archive.
pub fn pack<'a>(files: &[(&'a str, &'a [u8])]) -> Result<Packed<'a>, Error> {
    use md5::Digest;
    let originals: Files<'_> = files
        .iter()
        .copied()
        .filter(|&(path, _)| place(path).is_none())
        .collect();
    let lookup: HashMap<_, _> = files.iter().copied().collect();
    let zipped = zip_pattern(&originals);
    let mut packed = Vec::with_capacity(originals.len());
    for (path, data) in originals {
        let mut out = Cow::Borrowed(data);
        if is_mnova(path, data) {
            let mut at = data.len();
            for e in mnova::parse_embedded(data)? {
                let new = member(&lookup, path, at, &e.name)?;
                if new != e.text {
                    let stored = deflate::zlib(new, e.end - e.start).ok_or(Refusal::TooTight)?;
                    out.to_mut()[e.start..e.end].copy_from_slice(&stored);
                }
                at += e.text.len();
            }
        }
        if zipped.is_some_and(|r| r.is_match(&path.to_lowercase())) {
            out = rezip(path, data, &lookup)?;
        }
        packed.push((path, out));
    }
    let indices: HashMap<_, _> = packed
        .iter()
        .enumerate()
        .map(|(i, (p, _))| (*p, i))
        .collect();
    let methods: Vec<usize> = (0..packed.len())
        .filter(|&i| packed[i].0.to_lowercase().ends_with(".mfx"))
        .collect();
    let mut moved = true;
    for _ in 0..=methods.len() {
        if !moved {
            break;
        }
        moved = false;
        for &index in &methods {
            let (path, data) = &packed[index];
            let prefix = path.rfind('/').map_or("", |p| &path[..=p]);
            let mut patches = Vec::new();
            for m in pattern!(regex::bytes::Regex, MFX_FILE).captures_iter(data) {
                let (_, [_, name, _, _, _]) = m.extract();
                let name = std::str::from_utf8(name).map_err(|_| {
                    crate::Error::invalid(
                        VendorFormat::OpenLabAcaml,
                        Kind::malformed("a listed method file name is not UTF-8"),
                    )
                    .in_file(path.to_string())
                })?;
                if let Some(&i) =
                    indices.get(format!("{prefix}{}", crate::html::unescape(name)).as_str())
                    && let Some(hash) = m.get(4)
                {
                    patches.push((
                        hash.range(),
                        md5::Md5::digest(&packed[i].1)
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>(),
                    ));
                }
            }
            for (range, hash) in patches {
                if packed[index].1[range.clone()] != *hash.as_bytes() {
                    packed[index].1.to_mut()[range].copy_from_slice(hash.as_bytes());
                    moved = true;
                }
            }
        }
    }
    if moved {
        return Err(Refusal::Unsettled.into());
    }
    Ok(packed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use md5::Digest;

    fn listing(name: &str) -> Vec<u8> {
        format!(
            r#"<File Path="{name}" IdentifierAlgorithm="MD5" Identifier="00000000000000000000000000000000"/>"#
        )
        .into_bytes()
    }

    fn md5(data: &[u8]) -> String {
        md5::Md5::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn a_chain_of_methods_gives_each_listed_file_s_final_md5() -> Result<(), Error> {
        let (a, b, c) = (listing("b.mfx"), listing("c.mfx"), b"data".to_vec());
        let packed = pack(&[("r/a.mfx", &a), ("r/b.mfx", &b), ("r/c.mfx", &c)])?;
        let bytes: HashMap<_, _> = packed.iter().map(|(p, d)| (*p, d.as_ref())).collect();
        let a = String::from_utf8_lossy(bytes["r/a.mfx"]);
        let b = String::from_utf8_lossy(bytes["r/b.mfx"]);
        assert!(b.contains(&md5(bytes["r/c.mfx"])));
        assert!(a.contains(&md5(bytes["r/b.mfx"])));
        Ok(())
    }

    #[test]
    fn methods_that_list_each_other_are_refused() {
        let (a, b) = (listing("b.mfx"), listing("a.mfx"));
        assert!(matches!(
            pack(&[("r/a.mfx", &a), ("r/b.mfx", &b)]),
            Err(Error::Refused(Refusal::Unsettled))
        ));
    }
}
