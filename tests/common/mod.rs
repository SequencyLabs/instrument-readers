//! Shared synthetic fixture builders and cleaning helpers for integration tests.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::io::Write as _;

use flate2::Compression;
use flate2::write::{DeflateEncoder, ZlibEncoder};
use sequency_instruments::ole::OLE_MAGIC;
use sequency_instruments::written;

const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE_SECT: u32 = 0xFFFF_FFFF;
const FAT_SECT: u32 = 0xFFFF_FFFD;

/// Builds an in-memory ZIP archive from `(name, data, deflate)` entries.
pub fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, raw, deflate) in entries {
        let lfh_offset = out.len() as u32;
        let crc = crc32fast::hash(raw);
        let (method, payload): (u16, Vec<u8>) = if deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw).unwrap();
            (8, enc.finish().unwrap())
        } else {
            (0, raw.to_vec())
        };

        let name_bytes = name.as_bytes();
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        central.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&lfh_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Builds a valid OLE2 compound file with interleaved 512-byte regular sectors and 64-byte mini-sectors.
pub fn build_compound_file(streams: &[(&str, &[u8])]) -> Vec<u8> {
    let sector = 512usize;
    let mini = 64usize;

    let small: Vec<(&str, &[u8])> = streams
        .iter()
        .copied()
        .filter(|(_, d)| d.len() < 4096)
        .collect();
    let big: Vec<(&str, &[u8])> = streams
        .iter()
        .copied()
        .filter(|(_, d)| d.len() >= 4096)
        .collect();

    let mini_counts: Vec<usize> = small.iter().map(|(_, d)| d.len().div_ceil(mini)).collect();
    let mini_chains = interleave(&mini_counts);
    let total_mini: usize = mini_chains.iter().map(Vec::len).sum();
    let mut minifat = vec![FREE_SECT; total_mini];
    link_chains(&mini_chains, &mut minifat);

    let mut ministream = vec![0u8; total_mini * mini];
    for (chain, (_, data)) in mini_chains.iter().zip(small.iter()) {
        for (i, &m) in chain.iter().enumerate() {
            let m_idx = m as usize;
            let src_start = i * mini;
            let src_end = (src_start + mini).min(data.len());
            let slice = &data[src_start..src_end];
            ministream[m_idx * mini..m_idx * mini + slice.len()].copy_from_slice(slice);
        }
    }

    let mut storage_set = std::collections::BTreeSet::new();
    for &(path, _) in streams {
        let parts: Vec<&str> = path.split('/').collect();
        for depth in 1..parts.len() {
            storage_set.insert(parts[..depth].join("/"));
        }
    }
    let storages: Vec<String> = storage_set.into_iter().collect();

    let mut entries: Vec<String> = vec![String::new()];
    entries.extend(storages.iter().cloned());
    entries.extend(streams.iter().map(|&(p, _)| p.to_owned()));

    let mut content: Vec<&[u8]> = vec![&ministream];
    content.extend(big.iter().map(|&(_, d)| d));
    let reg_counts: Vec<usize> = content.iter().map(|d| d.len().div_ceil(sector)).collect();
    let chains = interleave(&reg_counts);
    let used: usize = chains.iter().map(Vec::len).sum();

    let dir_sectors = (entries.len() * 128).div_ceil(sector).max(1);
    let minifat_sectors = (minifat.len() * 4).div_ceil(sector);
    let mut fat_sectors = 1usize;
    while fat_sectors * (sector / 4) < used + dir_sectors + minifat_sectors + fat_sectors {
        fat_sectors += 1;
    }

    let first_dir = used;
    let first_minifat = used + dir_sectors;
    let first_fat = first_minifat + minifat_sectors;
    let mut fat = vec![FREE_SECT; fat_sectors * (sector / 4)];
    link_chains(&chains, &mut fat);
    let dir_chain: Vec<u32> = (first_dir..first_minifat).map(|n| n as u32).collect();
    let mf_chain: Vec<u32> = (first_minifat..first_fat).map(|n| n as u32).collect();
    link_chains(&[dir_chain, mf_chain], &mut fat);
    for slot in &mut fat[first_fat..first_fat + fat_sectors] {
        *slot = FAT_SECT;
    }

    let mut body = vec![0u8; (first_fat + fat_sectors) * sector];
    for (chain, data) in chains.iter().zip(content.iter()) {
        for (i, &s) in chain.iter().enumerate() {
            let s_idx = s as usize;
            let src_start = i * sector;
            let src_end = (src_start + sector).min(data.len());
            let slice = &data[src_start..src_end];
            body[s_idx * sector..s_idx * sector + slice.len()].copy_from_slice(slice);
        }
    }

    let mut starts = std::collections::BTreeMap::new();
    starts.insert(
        String::new(),
        if minifat.is_empty() {
            END_OF_CHAIN
        } else {
            chains[0][0]
        },
    );
    for (i, &(p, _)) in small.iter().enumerate() {
        let start = mini_chains[i].first().copied().unwrap_or(END_OF_CHAIN);
        starts.insert(p.to_owned(), start);
    }
    for (i, &(p, _)) in big.iter().enumerate() {
        let start = chains[1 + i].first().copied().unwrap_or(END_OF_CHAIN);
        starts.insert(p.to_owned(), start);
    }

    let mut sizes = std::collections::BTreeMap::new();
    sizes.insert(String::new(), ministream.len() as u32);
    for &(p, d) in streams {
        sizes.insert(p.to_owned(), d.len() as u32);
    }

    let index_map: std::collections::BTreeMap<&str, u32> = entries
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i as u32))
        .collect();

    let mut kids: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    kids.insert(String::new(), Vec::new());
    for st in &storages {
        kids.insert(st.clone(), Vec::new());
    }
    for p in &entries[1..] {
        let parent = p.rsplit_once('/').map_or("", |(par, _)| par);
        kids.get_mut(parent).unwrap().push(p.clone());
    }

    let mut directory = Vec::with_capacity(dir_sectors * sector);
    for p in &entries {
        let (parent, leaf) = match p.rsplit_once('/') {
            Some((par, l)) => (par, l),
            None => ("", p.as_str()),
        };
        let right = if p.is_empty() {
            FREE_SECT
        } else {
            let sibs = &kids[parent];
            let pos = sibs.iter().position(|x| x == p).unwrap();
            sibs.get(pos + 1)
                .map_or(FREE_SECT, |next| index_map[next.as_str()])
        };
        let child = kids
            .get(p)
            .and_then(|c| c.first())
            .map_or(FREE_SECT, |first| index_map[first.as_str()]);
        let display_name = if p.is_empty() { "Root Entry" } else { leaf };
        let kind: u8 = if p.is_empty() {
            5
        } else if kids.contains_key(p) {
            1
        } else {
            2
        };

        let mut slot = [0u8; 128];
        let mut utf16 = encode_utf16le(display_name);
        utf16.extend_from_slice(&[0, 0]);
        slot[..utf16.len()].copy_from_slice(&utf16);
        slot[64..66].copy_from_slice(&(utf16.len() as u16).to_le_bytes());
        slot[66] = kind;
        slot[67] = 1;
        slot[68..72].copy_from_slice(&FREE_SECT.to_le_bytes());
        slot[72..76].copy_from_slice(&right.to_le_bytes());
        slot[76..80].copy_from_slice(&child.to_le_bytes());
        let start_sec = if kind == 1 {
            0
        } else {
            starts.get(p).copied().unwrap_or(END_OF_CHAIN)
        };
        let sz = sizes.get(p).copied().unwrap_or(0);
        slot[116..120].copy_from_slice(&start_sec.to_le_bytes());
        slot[120..124].copy_from_slice(&sz.to_le_bytes());
        directory.extend_from_slice(&slot);
    }
    while directory.len() < dir_sectors * sector {
        let mut empty = [0u8; 128];
        empty[68..72].copy_from_slice(&FREE_SECT.to_le_bytes());
        empty[72..76].copy_from_slice(&FREE_SECT.to_le_bytes());
        empty[76..80].copy_from_slice(&FREE_SECT.to_le_bytes());
        directory.extend_from_slice(&empty);
    }

    body[first_dir * sector..first_dir * sector + directory.len()].copy_from_slice(&directory);
    for (i, &m) in minifat.iter().enumerate() {
        let off = first_minifat * sector + i * 4;
        body[off..off + 4].copy_from_slice(&m.to_le_bytes());
    }
    for (i, &f) in fat.iter().enumerate() {
        let off = first_fat * sector + i * 4;
        body[off..off + 4].copy_from_slice(&f.to_le_bytes());
    }

    let mut header = vec![0u8; 512];
    header[..8].copy_from_slice(&OLE_MAGIC);
    header[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
    header[26..28].copy_from_slice(&3u16.to_le_bytes());
    header[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    header[30..32].copy_from_slice(&9u16.to_le_bytes());
    header[32..34].copy_from_slice(&6u16.to_le_bytes());
    header[44..48].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
    header[48..52].copy_from_slice(&(first_dir as u32).to_le_bytes());
    header[56..60].copy_from_slice(&4096u32.to_le_bytes());
    let mf_head = if minifat.is_empty() {
        END_OF_CHAIN
    } else {
        first_minifat as u32
    };
    header[60..64].copy_from_slice(&mf_head.to_le_bytes());
    header[64..68].copy_from_slice(&(minifat_sectors as u32).to_le_bytes());
    header[68..72].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    header[72..76].copy_from_slice(&0u32.to_le_bytes());

    for idx in 0..109 {
        let sec = if idx < fat_sectors {
            (first_fat + idx) as u32
        } else {
            FREE_SECT
        };
        let off = 76 + idx * 4;
        header[off..off + 4].copy_from_slice(&sec.to_le_bytes());
    }

    header.extend_from_slice(&body);
    header
}

fn interleave(counts: &[usize]) -> Vec<Vec<u32>> {
    let mut chains = vec![Vec::new(); counts.len()];
    let max_count = counts.iter().copied().max().unwrap_or(0);
    let mut next = 0u32;
    for step in 0..max_count {
        for (idx, &count) in counts.iter().enumerate() {
            if step < count {
                chains[idx].push(next);
                next += 1;
            }
        }
    }
    chains
}

pub fn link_chains(chains: &[Vec<u32>], table: &mut [u32]) {
    for chain in chains {
        for (i, &cur) in chain.iter().enumerate() {
            let next = chain.get(i + 1).copied().unwrap_or(END_OF_CHAIN);
            table[cur as usize] = next;
        }
    }
}

pub fn encode_utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

pub fn qt_bytes(data: &[u8]) -> Vec<u8> {
    [&(data.len() as u32).to_be_bytes()[..], data].concat()
}

pub fn qt(text: &str) -> Vec<u8> {
    qt_bytes(
        &text
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    )
}

pub fn be32(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// An entry of a MestReNova file table: its name, flags and dates, its text in qCompress's frame,
/// the path it came from, and a null string.
pub fn mnova_file_entry(name: &str, text: &[u8], origin_path: &str) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(text).unwrap();
    let stream = encoder.finish().unwrap();
    [
        qt(name),
        be32(&[0x1f, 0]),
        b"\0%\x8bO\x03\x19\xde\x9c\xff".repeat(3),
        vec![0; 4],
        be32(&[stream.len() as u32 + 4, text.len() as u32]),
        stream,
        qt(origin_path),
        vec![0xff; 4],
    ]
    .concat()
}

/// A MestReNova parameter row: its header and id, the acqus key it shows or else its formula,
/// a tag, its value, the id's last byte, and its label.
pub fn mnova_row(
    label: &str,
    value: &str,
    key: &str,
    formula: &str,
    id: u32,
    version: u32,
) -> Vec<u8> {
    let header = [&be32(&[13, 5, 0])[..], &[1], &be32(&[id, 1])].concat();
    let header = if version == 14 {
        [header, be32(&[8, 0xffff_ffff, 0])].concat()
    } else {
        [header, be32(&[0])].concat()
    };
    let none = if version == 14 {
        vec![0xff; 4]
    } else {
        vec![0; 4]
    };
    let shows = if key.is_empty() {
        let formula = if formula.is_empty() {
            vec![0xff; 4]
        } else {
            qt(formula)
        };
        [none, formula].concat()
    } else {
        [qt("acqus"), qt(key)].concat()
    };
    let value = if value.is_empty() {
        vec![0xff; 4]
    } else {
        qt(value)
    };
    [header, shows, vec![0xff], value, vec![id as u8], qt(label)].concat()
}

pub fn mask_placed_values(
    format: &str,
    path: &str,
    data: &[u8],
) -> Result<Vec<u8>, written::Error> {
    let mut clean = data.to_vec();
    let values = written::read(format, path, data)?;
    for v in values {
        if let Some(at) = v.at {
            if at + v.value.len() <= clean.len() {
                for b in &mut clean[at..at + v.value.len()] {
                    if *b != 0 {
                        *b = b'X';
                    }
                }
            }
        } else if !v.value.is_empty() {
            let needle = [v.before, v.value, v.after].concat();
            if !needle.is_empty() {
                let mut pos = 0;
                while let Some(rel) = memchr::memmem::find(&clean[pos..], &needle) {
                    let val_start = pos + rel + v.before.len();
                    let val_end = val_start + v.value.len();
                    for b in &mut clean[val_start..val_end] {
                        if *b != 0 {
                            *b = b'X';
                        }
                    }
                    pos = val_end;
                }
            }
        }
    }
    Ok(clean)
}

pub fn clean_mnova_document(doc: &[u8]) -> Result<Vec<u8>, written::Error> {
    let clean = mask_placed_values("mnova", "d.mnova", doc)?;
    let mut cleaned_members = Vec::new();
    for (key, text) in written::unpack(&[("d.mnova", doc)])? {
        let masked = mask_placed_values("mnova", &key, &text)?;
        cleaned_members.push((key, masked));
    }
    let mut files: Vec<(&str, &[u8])> = vec![("d.mnova", &clean)];
    files.extend(
        cleaned_members
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice())),
    );
    let mut packed = written::pack(&files)?;
    assert_eq!(packed.len(), 1);
    Ok(packed.remove(0).1.into_owned())
}
