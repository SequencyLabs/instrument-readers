//! Synthetic integration tests for the byte-complete Thermo Finnigan v66 `.raw` and `.sld`
//! reader and by-field masking through the single shared `written::Cleaner` + `measure::changed`
//! pipeline.

#![allow(clippy::expect_used)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;
use sequency_instruments::thermo::{
    FILE_HEADER_LEN, FILE_TYPE_METHOD, FILE_TYPE_RAW, FILE_TYPE_SLD, MAGIC, RUN_HEADER_LEN,
    ThermoKind, VERSION, parse_document, parse_raw_document, parse_sld_document,
};
use sequency_instruments::written::{self, Cleaner, Pattern, Words};

fn has_han(text: &str) -> bool {
    regex::Regex::new(r"\p{Han}").is_ok_and(|han| han.is_match(text))
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn pstr(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = Vec::with_capacity(4 + units.len() * 2);
    out.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn put_fixed_utf16(dst: &mut [u8], s: &str) {
    let bytes = utf16le(s);
    let n = bytes.len().min(dst.len());
    dst[..n].copy_from_slice(&bytes[..n]);
}

fn put_fixed_ascii(dst: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let n = bytes.len().min(dst.len());
    dst[..n].copy_from_slice(&bytes[..n]);
}

fn build_file_header(
    file_type: u16,
    version: u32,
    logins: [&str; 4],
    tag: &str,
    stale_post_nul_on_slot1: Option<&str>,
) -> Vec<u8> {
    let mut h = vec![0u8; FILE_HEADER_LEN];
    h[..MAGIC.len()].copy_from_slice(MAGIC);
    h[0x22..0x24].copy_from_slice(&file_type.to_le_bytes());
    h[0x24..0x28].copy_from_slice(&version.to_le_bytes());
    let ticks: u64 = 133_400_000_000_000_000;
    h[0x28..0x30].copy_from_slice(&ticks.to_le_bytes());
    h[0x98..0xA0].copy_from_slice(&ticks.to_le_bytes());
    let offsets = [0x30usize, 0x62, 0xA0, 0xD2];
    for (off, login) in offsets.into_iter().zip(logins) {
        put_fixed_utf16(&mut h[off..off + 50], login);
    }
    if let Some(stale) = stale_post_nul_on_slot1 {
        put_fixed_utf16(&mut h[0x62..0x62 + 50], stale);
        h[0x62] = 0;
        h[0x63] = 0;
    }
    h[0x104..0x108].copy_from_slice(&1u32.to_le_bytes());
    put_fixed_utf16(&mut h[0x148..0x148 + 1028], tag);
    h
}

fn build_seq_row(
    sample: &str,
    comment: &str,
    data_file: &str,
    folder: &str,
    vial: &str,
) -> Vec<u8> {
    let mut out = vec![0u8; 64];
    out[4..8].copy_from_slice(&1u32.to_le_bytes());
    put_fixed_utf16(&mut out[12..24], vial);
    out[24..32].copy_from_slice(&1.0f64.to_le_bytes());
    out[56..64].copy_from_slice(&1.0f64.to_le_bytes());
    for i in 0..31 {
        if i == 16 {
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        let s = match i {
            1 => sample,
            2 => "ID-01",
            3 => comment,
            4 => "StudyA",
            9 => "C:\\TraceFinderData\\Methods\\Test.meth",
            11 => data_file,
            12 => folder,
            13 => vial,
            _ => "",
        };
        out.extend_from_slice(&pstr(s));
    }
    out
}

fn build_sld(version: u32, rows: &[Vec<u8>]) -> Vec<u8> {
    let mut out = build_file_header(
        FILE_TYPE_SLD,
        VERSION,
        ["LAB\\alice", "高培珍", "LAB\\bob", "OPERATOR01"],
        "",
        None,
    );
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..21 {
        out.extend_from_slice(&80i16.to_le_bytes());
    }
    for i in 0..21u16 {
        out.extend_from_slice(&i.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    for h in ["Study", "Client", "实验室", "Company", "Phone"] {
        out.extend_from_slice(&pstr(h));
    }
    out.extend_from_slice(&[0u8; 64]);
    out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    for row in rows {
        out.extend_from_slice(row);
    }
    if version == 4 {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out
}

thread_local! {
    /// When set, `build_synthetic_raw` lays the method streams out in a mini stream, as files under 4,096 bytes are.
    static MINI_STREAMS: Cell<bool> = const { Cell::new(false) };
    /// When set, `build_synthetic_raw` writes these bytes as the TuneGDH and its records.
    static TUNE_GDH: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

fn build_ole2_compound(streams: &[(&str, &[u8])], slack_garbage: &[u8]) -> Vec<u8> {
    const SEC: usize = 512;
    const FREESECT: u32 = 0xFFFF_FFFF;
    const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
    const FATSECT: u32 = 0xFFFF_FFFD;

    let mut storages: Vec<String> = Vec::new();
    for &(path, _) in streams {
        if let Some((parent, _)) = path.split_once('/')
            && !storages.iter().any(|s| s == parent)
        {
            storages.push(parent.to_owned());
        }
    }

    let mut data_sectors: Vec<[u8; SEC]> = Vec::new();
    let mut fat_entries: Vec<u32> = Vec::new();
    let mut stream_starts: Vec<(u32, usize)> = Vec::new();

    for &(_, content) in streams {
        let start_sec = data_sectors.len() as u32;
        let n_secs = content.len().div_ceil(SEC).max(1);
        for s_idx in 0..n_secs {
            let mut sec = [0u8; SEC];
            let lo = s_idx * SEC;
            let hi = (lo + SEC).min(content.len());
            if lo < hi {
                sec[..hi - lo].copy_from_slice(&content[lo..hi]);
            }
            if s_idx + 1 == n_secs && hi - lo < SEC && !slack_garbage.is_empty() {
                let tail = &mut sec[hi - lo..];
                let copy = slack_garbage.len().min(tail.len());
                tail[..copy].copy_from_slice(&slack_garbage[..copy]);
            }
            data_sectors.push(sec);
            let next = if s_idx + 1 == n_secs {
                ENDOFCHAIN
            } else {
                start_sec + s_idx as u32 + 1
            };
            fat_entries.push(next);
        }
        stream_starts.push((start_sec, content.len()));
    }

    let mut entries: Vec<(String, u8, u32, usize)> = Vec::new();
    entries.push(("Root Entry".to_owned(), 5, ENDOFCHAIN, 0));
    let mut storage_ids: Vec<(String, u32)> = Vec::new();
    for st in &storages {
        let id = entries.len() as u32;
        storage_ids.push((st.clone(), id));
        entries.push((st.clone(), 1, 0, 0));
    }
    let mut root_children: Vec<u32> = storage_ids.iter().map(|&(_, id)| id).collect();
    let mut storage_children: Vec<Vec<u32>> = vec![Vec::new(); storages.len()];

    for (idx, &(path, _)) in streams.iter().enumerate() {
        let (start_sec, size) = stream_starts[idx];
        let id = entries.len() as u32;
        if let Some((parent, child)) = path.split_once('/') {
            entries.push((child.to_owned(), 2, start_sec, size));
            let p_idx = storages.iter().position(|s| s == parent).unwrap_or(0);
            storage_children[p_idx].push(id);
        } else {
            entries.push((path.to_owned(), 2, start_sec, size));
            root_children.push(id);
        }
    }

    let n_dir_secs = entries.len().div_ceil(4);
    let dir_start_sec = data_sectors.len() as u32;
    let mut dir_bytes = vec![0u8; n_dir_secs * SEC];
    for i in 0..(n_dir_secs * 4) {
        let base = i * 128;
        if i >= entries.len() {
            dir_bytes[base + 68..base + 80].fill(0xFF);
            continue;
        }
        let (ref name, etype, start_sec, size) = entries[i];
        let name_u16 = utf16le(name);
        dir_bytes[base..base + name_u16.len()].copy_from_slice(&name_u16);
        let name_byte_len = (name_u16.len() + 2) as u16;
        dir_bytes[base + 64..base + 66].copy_from_slice(&name_byte_len.to_le_bytes());
        dir_bytes[base + 66] = etype;
        dir_bytes[base + 67] = 1;
        dir_bytes[base + 68..base + 72].copy_from_slice(&FREESECT.to_le_bytes());
        dir_bytes[base + 72..base + 76].copy_from_slice(&FREESECT.to_le_bytes());
        dir_bytes[base + 76..base + 80].copy_from_slice(&FREESECT.to_le_bytes());
        dir_bytes[base + 116..base + 120].copy_from_slice(&start_sec.to_le_bytes());
        dir_bytes[base + 120..base + 124].copy_from_slice(&(size as u32).to_le_bytes());
    }

    let link_chain = |buf: &mut [u8], parent_id: usize, kids: &[u32]| {
        if let Some(&first) = kids.first() {
            buf[parent_id * 128 + 76..parent_id * 128 + 80].copy_from_slice(&first.to_le_bytes());
            for pair in kids.windows(2) {
                let cur = pair[0] as usize;
                buf[cur * 128 + 72..cur * 128 + 76].copy_from_slice(&pair[1].to_le_bytes());
            }
        }
    };
    link_chain(&mut dir_bytes, 0, &root_children);
    for (s_idx, &(_, id)) in storage_ids.iter().enumerate() {
        link_chain(&mut dir_bytes, id as usize, &storage_children[s_idx]);
    }

    for s_idx in 0..n_dir_secs {
        let mut sec = [0u8; SEC];
        sec.copy_from_slice(&dir_bytes[s_idx * SEC..(s_idx + 1) * SEC]);
        data_sectors.push(sec);
        let next = if s_idx + 1 == n_dir_secs {
            ENDOFCHAIN
        } else {
            dir_start_sec + s_idx as u32 + 1
        };
        fat_entries.push(next);
    }

    let fat_sec = data_sectors.len() as u32;
    fat_entries.push(FATSECT);
    let mut fat_sector_bytes = [0u8; SEC];
    for idx in 0..(SEC / 4) {
        let val = fat_entries.get(idx).copied().unwrap_or(FREESECT);
        fat_sector_bytes[idx * 4..idx * 4 + 4].copy_from_slice(&val.to_le_bytes());
    }
    data_sectors.push(fat_sector_bytes);

    let mut hdr = vec![0u8; SEC];
    hdr[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    hdr[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
    hdr[26..28].copy_from_slice(&3u16.to_le_bytes());
    hdr[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    hdr[30..32].copy_from_slice(&9u16.to_le_bytes());
    hdr[32..34].copy_from_slice(&6u16.to_le_bytes());
    hdr[44..48].copy_from_slice(&1u32.to_le_bytes());
    hdr[48..52].copy_from_slice(&dir_start_sec.to_le_bytes());
    hdr[56..60].copy_from_slice(&0u32.to_le_bytes());
    hdr[60..64].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
    hdr[68..72].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
    for i in 0..109 {
        let val = if i == 0 { fat_sec } else { FREESECT };
        hdr[76 + i * 4..80 + i * 4].copy_from_slice(&val.to_le_bytes());
    }

    let mut out = Vec::with_capacity(SEC + data_sectors.len() * SEC);
    out.extend_from_slice(&hdr);
    for sec in data_sectors {
        out.extend_from_slice(&sec);
    }
    out
}

/// An OLE2 compound file whose streams (each under 4,096 bytes) sit in the Root Entry's mini stream, with a MiniFAT.
fn build_ole2_mini(streams: &[(&str, &[u8])]) -> Vec<u8> {
    const SEC: usize = 512;
    const MINI: usize = 64;
    const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
    const FATSECT: u32 = 0xFFFF_FFFD;
    let chain = |first: u32, n: usize, i: usize| {
        if i + 1 == n {
            ENDOFCHAIN
        } else {
            first + i as u32 + 1
        }
    };

    let mut mini = Vec::new();
    let mut minifat: Vec<u32> = Vec::new();
    let mut starts = Vec::new();
    for &(_, content) in streams {
        if content.is_empty() {
            starts.push((ENDOFCHAIN, 0));
            continue;
        }
        let first = minifat.len() as u32;
        let n = content.len().div_ceil(MINI);
        mini.extend_from_slice(content);
        mini.resize(mini.len().next_multiple_of(MINI), 0);
        minifat.extend((0..n).map(|i| chain(first, n, i)));
        starts.push((first, content.len()));
    }

    let mut sectors: Vec<u8> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    let push_run = |bytes: &[u8], sectors: &mut Vec<u8>, fat: &mut Vec<u32>| {
        let first = fat.len() as u32;
        let n = bytes.len().div_ceil(SEC);
        sectors.extend_from_slice(bytes);
        sectors.resize(sectors.len().next_multiple_of(SEC), 0);
        fat.extend((0..n).map(|i| chain(first, n, i)));
        first
    };
    let root_first = push_run(&mini, &mut sectors, &mut fat);
    let mut minifat_bytes: Vec<u8> = minifat.iter().flat_map(|v| v.to_le_bytes()).collect();
    minifat_bytes.resize(minifat_bytes.len().next_multiple_of(SEC), 0xFF);
    let minifat_first = push_run(&minifat_bytes, &mut sectors, &mut fat);

    let mut storages: Vec<&str> = Vec::new();
    for &(path, _) in streams {
        if let Some((parent, _)) = path.split_once('/')
            && !storages.contains(&parent)
        {
            storages.push(parent);
        }
    }
    let mut entries: Vec<(&str, u8, u32, usize)> = vec![("Root Entry", 5, root_first, mini.len())];
    entries.extend(storages.iter().map(|&st| (st, 1, 0, 0)));
    let mut children: Vec<Vec<u32>> = vec![(1..=storages.len() as u32).collect()];
    children.extend(storages.iter().map(|_| Vec::new()));
    for (&(path, _), &(start, size)) in streams.iter().zip(&starts) {
        let id = entries.len() as u32;
        let (parent, name) = match path.split_once('/') {
            Some((parent, name)) => (
                1 + storages.iter().position(|&s| s == parent).unwrap_or(0),
                name,
            ),
            None => (0, path),
        };
        entries.push((name, 2, start, size));
        children[parent].push(id);
    }
    let mut dir = vec![0u8; entries.len().div_ceil(4) * SEC];
    for (i, slot) in dir.chunks_mut(128).enumerate() {
        slot[68..80].fill(0xFF);
        let Some(&(name, etype, start, size)) = entries.get(i) else {
            continue;
        };
        let name = utf16le(name);
        slot[..name.len()].copy_from_slice(&name);
        slot[64..66].copy_from_slice(&(name.len() as u16 + 2).to_le_bytes());
        slot[66] = etype;
        slot[67] = 1;
        slot[116..120].copy_from_slice(&start.to_le_bytes());
        slot[120..124].copy_from_slice(&(size as u32).to_le_bytes());
    }
    for (parent, kids) in children.iter().enumerate() {
        if let Some(&first) = kids.first() {
            dir[parent * 128 + 76..parent * 128 + 80].copy_from_slice(&first.to_le_bytes());
        }
        for pair in kids.windows(2) {
            let at = pair[0] as usize * 128 + 72;
            dir[at..at + 4].copy_from_slice(&pair[1].to_le_bytes());
        }
    }
    let dir_first = push_run(&dir, &mut sectors, &mut fat);
    let fat_sec = fat.len() as u32;
    fat.push(FATSECT);
    let mut fat_bytes: Vec<u8> = fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    fat_bytes.resize(SEC, 0xFF);
    sectors.extend_from_slice(&fat_bytes);

    let mut out = vec![0u8; SEC];
    out[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
    out[26..28].copy_from_slice(&3u16.to_le_bytes());
    out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    out[30..32].copy_from_slice(&9u16.to_le_bytes());
    out[32..34].copy_from_slice(&6u16.to_le_bytes());
    out[44..48].copy_from_slice(&1u32.to_le_bytes());
    out[48..52].copy_from_slice(&dir_first.to_le_bytes());
    out[56..60].copy_from_slice(&4096u32.to_le_bytes());
    out[60..64].copy_from_slice(&minifat_first.to_le_bytes());
    out[64..68].copy_from_slice(&((minifat_bytes.len() / SEC) as u32).to_le_bytes());
    out[68..72].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
    out[76..80].copy_from_slice(&fat_sec.to_le_bytes());
    out[80..SEC].fill(0xFF);
    out.extend_from_slice(&sectors);
    out
}

fn gzip_bytes(input: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    let _ = enc.write_all(input);
    let mut out = enc.finish().unwrap_or_default();
    if out.len() >= 10 {
        out[3] = 0;
        out[4..8].fill(0);
        out[8] = 4;
        out[9] = 0;
    }
    out
}

fn build_synthetic_raw(
    include_method: bool,
    include_aux: bool,
    extra_ole_stream: Option<(&str, &[u8])>,
    tsq_xml: &str,
) -> Vec<u8> {
    let mut buf = build_file_header(
        FILE_TYPE_RAW,
        VERSION,
        ["LAB\\chemist", "高培珍", "Xcalibur_System", "PC\\TSQ9610"],
        "",
        None,
    );
    buf.extend_from_slice(&build_seq_row(
        "高培珍样品-01",
        "备注-测试",
        "C:\\TraceFinderData\\Projects\\17F\\sample.raw",
        "C:\\TraceFinderData\\Projects\\17F",
        "48",
    ));
    buf.extend_from_slice(&[0u8; 24]);
    buf.extend_from_slice(&pstr("AS-NOTE"));

    let rfi_start = buf.len();
    buf.extend_from_slice(&[0u8; 0x740]);
    buf[rfi_start..rfi_start + 4].copy_from_slice(&(u32::from(include_method)).to_le_bytes());
    for h in [
        "Study",
        "Client",
        "Laboratory",
        "Company",
        "Phone",
        "WORKSTATION01",
    ] {
        buf.extend_from_slice(&pstr(h));
    }

    if include_method {
        buf.extend_from_slice(&build_file_header(
            FILE_TYPE_METHOD,
            VERSION,
            ["LAB\\method_author", "", "LAB\\method_editor", ""],
            "New Method",
            None,
        ));
        let lcq_hdr = build_file_header(
            FILE_TYPE_METHOD,
            VERSION,
            ["LAB\\lcq_user", "", "LAB\\lcq_editor", ""],
            "New Method",
            Some("STALE_LOGIN_TAIL"),
        );
        let sii_xml = concat!(
            "<CmData><Server value=\"WORKSTATION01\"/>",
            "<Name value=\"CustomMethod\"/>",
            "<Property Name=\"UserName\" Value=\"AliceChemist\"/>",
            "<Property Name=\"ComputerName\" Value=\"WORKSTATION01\"/>",
            "<Property Name=\"Comment\" Value=\"测试备注\"/>",
            "<Property Name=\"Nominal\" Value=\"150.0\"/>",
            "</CmData>"
        );
        let sii_text =
            utf16le("Name: 定制方法\r\nInstrument: GC on WORKSTATION01\r\nComment: 备注\r\n");
        let tsq_text = utf16le("Description: 质谱方法说明\r\nScanRate: 500\r\n");
        let tsq_gz = gzip_bytes(tsq_xml.as_bytes());
        let mut streams: Vec<(&str, &[u8])> = vec![
            ("AuditData", &[0, 0, 0, 0]),
            ("LCQ Header", &lcq_hdr),
            ("SiiXcalibur/Data", sii_xml.as_bytes()),
            ("SiiXcalibur/Text", &sii_text),
            ("TSQ8/Data", &tsq_gz),
            ("TSQ8/Text", &tsq_text),
        ];
        if let Some(extra) = extra_ole_stream {
            streams.push(extra);
        }
        let ole = if MINI_STREAMS.with(Cell::get) {
            build_ole2_mini(&streams)
        } else {
            build_ole2_compound(&streams, b"LEFTOVER_SLACK_BYTES")
        };
        buf.extend_from_slice(&(ole.len() as u32).to_le_bytes());
        buf.extend_from_slice(&pstr("C:\\TraceFinderData\\Methods\\Secret.meth"));
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&pstr("Thermo Scientific SII for Xcalibur"));
        buf.extend_from_slice(&pstr("SiiXcalibur"));
        buf.extend_from_slice(&pstr("Thermo TSQ Series"));
        buf.extend_from_slice(&pstr("TSQ8"));
        buf.extend_from_slice(&ole);
    }

    let data_addr = buf.len();
    buf[rfi_start + 0x328..rfi_start + 0x330].copy_from_slice(&(data_addr as u64).to_le_bytes());

    let mut controllers: Vec<(u32, u32, usize)> = Vec::new();

    let ms_data_addr = buf.len();
    let scans_data: [(f64, &[(f32, f32)]); 2] = [
        (0.5, &[(50.0, 100.0), (91.0, 500.0)]),
        (1.5, &[(57.0, 250.0)]),
    ];
    let mut scan_index = Vec::new();
    for (idx, &(rt, peaks)) in scans_data.iter().enumerate() {
        let start_rel = (buf.len() - ms_data_addr) as u32;
        for &(mz, inten) in peaks {
            buf.extend_from_slice(&mz.to_le_bytes());
            buf.extend_from_slice(&inten.to_le_bytes());
        }
        buf.extend(std::iter::repeat_n(0u8, peaks.len()));
        let pkt_rel = (buf.len() - ms_data_addr) as u64;
        let mut pkt = [0u8; 56];
        pkt[4..8].copy_from_slice(&40.0f32.to_le_bytes());
        pkt[8..12].copy_from_slice(&500.0f32.to_le_bytes());
        pkt[12..20].copy_from_slice(&0.066f64.to_le_bytes());
        pkt[20..24].copy_from_slice(&start_rel.to_le_bytes());
        pkt[48..52].copy_from_slice(&((peaks.len() * 8) as u32).to_le_bytes());
        buf.extend_from_slice(&pkt);

        let tic: f64 = peaks.iter().map(|&(_, i)| f64::from(i)).sum();
        let mut entry = [0u8; 88];
        entry[12..16].copy_from_slice(&((idx as u32) + 1).to_le_bytes());
        entry[16..20].copy_from_slice(&24u32.to_le_bytes());
        entry[20..24].copy_from_slice(&2u32.to_le_bytes());
        entry[24..32].copy_from_slice(&rt.to_le_bytes());
        entry[32..40].copy_from_slice(&tic.to_le_bytes());
        entry[40..48].copy_from_slice(&500.0f64.to_le_bytes());
        entry[48..56].copy_from_slice(&91.0f64.to_le_bytes());
        entry[56..64].copy_from_slice(&40.0f64.to_le_bytes());
        entry[64..72].copy_from_slice(&500.0f64.to_le_bytes());
        entry[72..80].copy_from_slice(&pkt_rel.to_le_bytes());
        scan_index.extend_from_slice(&entry);
    }

    if include_aux {
        let aux_data_addr = buf.len();
        buf.extend_from_slice(&0u32.to_le_bytes());
        let aux_rh_off = buf.len();
        let mut rh = vec![0u8; RUN_HEADER_LEN];
        rh[0..4].copy_from_slice(&1u32.to_le_bytes());
        rh[16..20].copy_from_slice(&2u32.to_le_bytes());
        put_fixed_utf16(&mut rh[0xD4..0x248], "C#000");
        put_fixed_utf16(
            &mut rh[0x660..0x660 + 520],
            "C:\\TraceFinderData\\Projects\\17F\\sample.raw",
        );
        rh[0x1CE8..0x1CEC].copy_from_slice(&2u32.to_le_bytes());
        rh[0x1CEC..0x1CF0].copy_from_slice(&2u32.to_le_bytes());
        rh[0x1D28..0x1D2C].copy_from_slice(&5u32.to_le_bytes());
        rh[0x1D2C..0x1D30].copy_from_slice(&0u32.to_le_bytes());
        rh[0x1D30..0x1D38].copy_from_slice(&(aux_rh_off as u64).to_le_bytes());
        buf.extend_from_slice(&rh);

        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&5u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        for s in ["None", "None", "None", "None", "", "", "", ""] {
            buf.extend_from_slice(&pstr(s));
        }
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&5u32.to_le_bytes());
        for (dt, len, label) in [
            (13u32, 20u32, "User"),
            (13, 30, "Message"),
            (13, 20, "Text"),
            (13, 20, "Property name"),
            (13, 20, "Property value"),
        ] {
            buf.extend_from_slice(&dt.to_le_bytes());
            buf.extend_from_slice(&len.to_le_bytes());
            buf.extend_from_slice(&pstr(label));
        }

        let aux_inst_log_addr = buf.len();
        buf.extend_from_slice(&0.1f32.to_le_bytes());
        let mut slot = [0u8; 40];
        put_fixed_utf16(&mut slot, "LAB\\audit_user");
        buf.extend_from_slice(&slot);
        let mut msg = [0u8; 60];
        put_fixed_utf16(&mut msg, "Started by 高培珍");
        buf.extend_from_slice(&msg);
        let mut txt = [0u8; 40];
        put_fixed_utf16(&mut txt, "AuditDetail");
        buf.extend_from_slice(&txt);
        let mut pn = [0u8; 40];
        put_fixed_utf16(&mut pn, "UserName");
        buf.extend_from_slice(&pn);
        let mut pv = [0u8; 40];
        put_fixed_utf16(&mut pv, "SecretOperator");
        buf.extend_from_slice(&pv);

        buf.extend_from_slice(&0.2f32.to_le_bytes());
        buf.extend_from_slice(&[0u8; 40]);
        buf.extend_from_slice(&[0u8; 60]);
        buf.extend_from_slice(&[0u8; 40]);
        let mut pn2 = [0u8; 40];
        put_fixed_utf16(&mut pn2, "Flow.Nominal");
        buf.extend_from_slice(&pn2);
        let mut pv2 = [0u8; 40];
        put_fixed_utf16(&mut pv2, "1.000");
        buf.extend_from_slice(&pv2);

        let aux_err_addr = buf.len();
        buf.extend_from_slice(&0u32.to_le_bytes());
        let aux_si_addr = buf.len();

        buf[aux_rh_off + 0x1CF0..aux_rh_off + 0x1CF8]
            .copy_from_slice(&(aux_si_addr as u64).to_le_bytes());
        buf[aux_rh_off + 0x1CF8..aux_rh_off + 0x1D00]
            .copy_from_slice(&(aux_data_addr as u64).to_le_bytes());
        buf[aux_rh_off + 0x1D00..aux_rh_off + 0x1D08]
            .copy_from_slice(&(aux_inst_log_addr as u64).to_le_bytes());
        buf[aux_rh_off + 0x1D08..aux_rh_off + 0x1D10]
            .copy_from_slice(&(aux_err_addr as u64).to_le_bytes());
        controllers.push((5, 0, aux_rh_off));
    }

    let ms_rh_off = buf.len();
    let mut rh = vec![0u8; RUN_HEADER_LEN];
    rh[0..4].copy_from_slice(&1u32.to_le_bytes());
    rh[8..12].copy_from_slice(&1u32.to_le_bytes());
    rh[12..16].copy_from_slice(&2u32.to_le_bytes());
    rh[16..20].copy_from_slice(&1u32.to_le_bytes());
    rh[20..24].copy_from_slice(&1u32.to_le_bytes());
    rh[0x30..0x38].copy_from_slice(&600.0f64.to_le_bytes());
    rh[0x38..0x40].copy_from_slice(&40.0f64.to_le_bytes());
    rh[0x40..0x48].copy_from_slice(&500.0f64.to_le_bytes());
    rh[0x48..0x50].copy_from_slice(&0.5f64.to_le_bytes());
    rh[0x50..0x58].copy_from_slice(&1.5f64.to_le_bytes());
    rh[0x248..0x24C].copy_from_slice(&1u32.to_le_bytes());
    put_fixed_utf16(
        &mut rh[0x660..0x660 + 520],
        "C:\\TraceFinderData\\Projects\\17F\\sample.raw",
    );
    rh[0xE80..0xE88].copy_from_slice(&0.5f64.to_le_bytes());
    rh[0x1CD4..0x1CD8].copy_from_slice(&2u32.to_le_bytes());
    rh[0x1CD8..0x1CDC].copy_from_slice(&1u32.to_le_bytes());
    rh[0x1CE8..0x1CEC].copy_from_slice(&2u32.to_le_bytes());
    rh[0x1CEC..0x1CF0].copy_from_slice(&3u32.to_le_bytes());
    rh[0x1D28..0x1D2C].copy_from_slice(&0u32.to_le_bytes());
    rh[0x1D2C..0x1D30].copy_from_slice(&0u32.to_le_bytes());
    rh[0x1D30..0x1D38].copy_from_slice(&(ms_rh_off as u64).to_le_bytes());
    buf.extend_from_slice(&rh);

    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    for s in [
        "WORKSTATION01_TSQ",
        "TSQ 9610",
        "2211146",
        "5.1.110",
        "1.0",
        "",
        "",
        "Relative Abundance",
    ] {
        buf.extend_from_slice(&pstr(s));
    }
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend_from_slice(&10u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&pstr("Ion Source Temp Actual:"));
    buf.extend_from_slice(&12u32.to_le_bytes());
    buf.extend_from_slice(&8u32.to_le_bytes());
    buf.extend_from_slice(&pstr("CI Reagent Gas Port:"));

    let ms_inst_log_addr = buf.len();
    buf.extend_from_slice(&0.0f32.to_le_bytes());
    buf.extend_from_slice(&250.0f32.to_le_bytes());
    let mut st_ascii = [0u8; 8];
    put_fixed_ascii(&mut st_ascii, "Off");
    buf.extend_from_slice(&st_ascii);

    let ms_err_addr = buf.len();
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0.0f32.to_le_bytes());
    buf.extend_from_slice(&pstr("Segments at the start of the run have been skipped"));

    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&[0u8; 140]);
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&40.0f64.to_le_bytes());
    buf.extend_from_slice(&500.0f64.to_le_bytes());
    buf.extend_from_slice(&[0u8; 12]);
    buf.extend_from_slice(&pstr("Scan"));

    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&pstr("Scan Has Saturated Peaks:"));

    if let Some(tune) = TUNE_GDH.with(|t| t.borrow().clone()) {
        buf.extend_from_slice(&tune);
    } else {
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&10u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&pstr("Electron Energy:"));
        buf.extend_from_slice(&12.5f32.to_le_bytes());
    }

    let ms_si_addr = buf.len();
    buf.extend_from_slice(&scan_index);
    let ms_trailer_addr = buf.len();
    if include_method {
        buf.extend_from_slice(&0u32.to_le_bytes());
    }
    let ms_sp_addr = buf.len();
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&[0u8, 0u8]);

    buf[ms_rh_off + 0x1CF0..ms_rh_off + 0x1CF8].copy_from_slice(&(ms_si_addr as u64).to_le_bytes());
    buf[ms_rh_off + 0x1CF8..ms_rh_off + 0x1D00]
        .copy_from_slice(&(ms_data_addr as u64).to_le_bytes());
    buf[ms_rh_off + 0x1D00..ms_rh_off + 0x1D08]
        .copy_from_slice(&(ms_inst_log_addr as u64).to_le_bytes());
    buf[ms_rh_off + 0x1D08..ms_rh_off + 0x1D10]
        .copy_from_slice(&(ms_err_addr as u64).to_le_bytes());
    buf[ms_rh_off + 0x1D18..ms_rh_off + 0x1D20]
        .copy_from_slice(&(ms_trailer_addr as u64).to_le_bytes());
    buf[ms_rh_off + 0x1D20..ms_rh_off + 0x1D28].copy_from_slice(&(ms_sp_addr as u64).to_le_bytes());
    controllers.push((0, 0, ms_rh_off));

    let cc = controllers.len() as u32;
    buf[rfi_start + 0x1C..rfi_start + 0x20].copy_from_slice(&cc.to_le_bytes());
    buf[rfi_start + 0x20..rfi_start + 0x24].copy_from_slice(&cc.to_le_bytes());
    for (i, &(k, n, off)) in controllers.iter().enumerate() {
        let base = rfi_start + 0x330 + i * 16;
        buf[base..base + 4].copy_from_slice(&k.to_le_bytes());
        buf[base + 4..base + 8].copy_from_slice(&n.to_le_bytes());
        buf[base + 8..base + 16].copy_from_slice(&(off as u64).to_le_bytes());
    }

    buf
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(haystack, needle).is_some()
}

fn build_cleaner(words: &[&str]) -> Cleaner {
    let mut map = HashMap::new();
    let utf8_pats: Vec<Pattern> = words
        .iter()
        .map(|w| (w.as_bytes().to_vec(), false))
        .collect();
    let utf16_pats: Vec<Pattern> = words.iter().map(|w| (utf16le(w), false)).collect();
    map.insert("utf-8", Words::new(utf8_pats));
    map.insert("utf-16-le", Words::new(utf16_pats));
    map.insert("utf-16-be", Words::new(Vec::new()));
    map.insert("gbk", Words::new(Vec::new()));
    Cleaner(map)
}

fn clean_single(name: &str, data: &[u8], words: &[&str]) -> Result<Vec<u8>, written::Error> {
    let cleaner = build_cleaner(words);
    let mut res = cleaner.files(&[(name, data)])?;
    assert_eq!(res.len(), 1);
    let changed_bytes = res.remove(0).changed;
    let copy = changed_bytes.as_deref();
    let changed = written::measure::changed(&[written::measure::Shipped {
        lab_path: name,
        lab: data,
        path: name,
        input: data,
        copy,
        translated: Vec::new(),
    }])?;
    assert!(
        changed.is_empty(),
        "measure::changed reported unexpected changes for {name}: {changed:?}"
    );
    Ok(changed_bytes.unwrap_or_else(|| data.to_vec()))
}

#[test]
fn full_raw_with_ole_method_and_aux_controller_cleans_through_written_cleaner() {
    let raw = build_synthetic_raw(
        true,
        true,
        None,
        "<TripleQuadMethod><ScanTimeSeconds>0.2</ScanTimeSeconds><MethodInstType>TSQ9610</MethodInstType></TripleQuadMethod>",
    );
    let doc = parse_raw_document(&raw).expect("synthetic .raw should parse byte-completely");
    assert_eq!(doc.kind, ThermoKind::Raw);
    assert_eq!(doc.controllers.len(), 2);
    assert!(doc.method_file.is_some());

    let cleaned = clean_single("run.raw", &raw, &["高培珍", "AliceChemist"])
        .expect("Cleaner + measure::changed should accept cleaned .raw");
    assert_eq!(cleaned.len(), raw.len());

    let reparsed = parse_raw_document(&cleaned).expect("cleaned .raw must re-parse cleanly");
    assert_eq!(reparsed.controllers.len(), 2);
    assert!(
        reparsed.strings.iter().all(|s| !has_han(&s.text)),
        "zero Han characters may survive in any decoded string field"
    );

    for secret in [
        "LAB\\chemist",
        "高培珍",
        "WORKSTATION01",
        "AliceChemist",
        "STALE_LOGIN_TAIL",
        "Secret.meth",
        "LAB\\audit_user",
        "SecretOperator",
        "AuditDetail",
        "定制方法",
        "质谱方法说明",
        "AS-NOTE",
        "LEFTOVER_SLACK_BYTES",
    ] {
        assert!(
            !contains_subslice(&cleaned, secret.as_bytes())
                && !contains_subslice(&cleaned, &utf16le(secret)),
            "secret {secret:?} survived in cleaned .raw"
        );
    }

    assert!(contains_subslice(&cleaned, &utf16le("TSQ 9610")));
    assert!(contains_subslice(&cleaned, &utf16le("Flow.Nominal")));
    assert!(contains_subslice(&cleaned, &utf16le("1.000")));
    assert!(contains_subslice(&cleaned, b"Off"));
    let mf = doc.method_file.as_ref().expect("method file present");
    assert!(
        mf.ole_unallocated
            .iter()
            .all(|&(a, b)| cleaned[a..b].iter().all(|&byte| byte == 0)),
        "OLE2 unallocated slack must be zeroed"
    );

    let cleaned_again = clean_single("run.raw", &cleaned, &["高培珍", "AliceChemist"])
        .expect("cleaning a second time must succeed");
    assert_eq!(cleaned_again, cleaned, "Cleaner must be idempotent");
}

#[test]
fn utf16_chinese_text_never_masks_to_u5858_in_raw_or_sld() {
    let u5858 = [0x58u8, 0x58u8];

    let row = build_seq_row(
        "高培珍样品",
        "成品检测备注",
        "C:\\数据\\高培珍\\测试.raw",
        "C:\\数据\\高培珍",
        "12",
    );
    let sld = build_sld(4, &[row]);
    let cleaned_sld =
        clean_single("seq.sld", &sld, &["高培珍"]).expect("Cleaner must clean Chinese .sld");
    let reparsed_sld = parse_sld_document(&cleaned_sld).expect("cleaned .sld must re-parse");
    for sf in &reparsed_sld.strings {
        assert!(
            !has_han(&sf.text),
            "Han character survived in .sld {:?}: {:?}",
            sf.role,
            sf.text
        );
        assert!(
            !sf.text.contains('\u{5858}'),
            "UTF-16LE Chinese masked to U+5858 in .sld {:?}",
            sf.role
        );
    }
    assert!(
        !contains_subslice(&cleaned_sld, &u5858),
        "raw 0x5858 pair appeared in cleaned .sld"
    );

    let raw = build_synthetic_raw(
        true,
        true,
        None,
        "<TripleQuadMethod><ScanTimeSeconds>0.2</ScanTimeSeconds><MethodInstType>TSQ9610</MethodInstType></TripleQuadMethod>",
    );
    let cleaned_raw =
        clean_single("run.raw", &raw, &["高培珍"]).expect("Cleaner must clean Chinese .raw");
    let reparsed_raw = parse_raw_document(&cleaned_raw).expect("cleaned .raw must re-parse");
    for sf in &reparsed_raw.strings {
        assert!(
            !has_han(&sf.text),
            "Han character survived in .raw {:?}: {:?}",
            sf.role,
            sf.text
        );
        assert!(
            !sf.text.contains('\u{5858}'),
            "UTF-16LE Chinese masked to U+5858 in .raw {:?}",
            sf.role
        );
    }
}

#[test]
fn sld_v2_and_v4_clean_through_written_cleaner() {
    let row1 = build_seq_row(
        "TBP-001",
        "测试样品",
        "C:\\Data\\高培珍\\TBP-001.raw",
        "C:\\Data\\高培珍",
        "12",
    );
    let row2 = build_seq_row("TBP-002", "", "TBP-002.raw", "C:\\Data", "13");

    for version in [2u32, 4u32] {
        let sld = build_sld(version, &[row1.clone(), row2.clone()]);
        let doc = parse_sld_document(&sld).expect("synthetic .sld should parse");
        assert_eq!(doc.kind, ThermoKind::Sld);
        assert_eq!(doc.sld_version, Some(version));
        assert_eq!(doc.rows.len(), 2);

        let cleaned =
            clean_single("seq.sld", &sld, &["高培珍", "alice"]).expect("Cleaner should clean .sld");
        let reparsed = parse_sld_document(&cleaned).expect("cleaned .sld must re-parse");
        assert_eq!(reparsed.rows.len(), 2);
        assert!(reparsed.strings.iter().all(|s| !has_han(&s.text)));
        for secret in ["LAB\\alice", "高培珍", "TBP-001", "TBP-002", "实验室"] {
            assert!(
                !contains_subslice(&cleaned, &utf16le(secret)),
                "secret {secret:?} survived in .sld v{version}"
            );
        }
    }
}

#[test]
fn chromeleon_style_embedded_raw_slice_cleans_through_written_cleaner() {
    let raw = build_synthetic_raw(false, false, None, "");
    let doc = parse_raw_document(&raw).expect("Chromeleon-style .raw slice should parse");
    assert!(doc.method_file.is_none());
    assert_eq!(doc.controllers.len(), 1);
    assert_eq!(doc.controllers[0].scans.len(), 2);

    let cleaned = clean_single("embedded.raw", &raw, &["高培珍"])
        .expect("Cleaner should clean embedded .raw");
    let reparsed = parse_raw_document(&cleaned).expect("cleaned embedded .raw must re-parse");
    assert_eq!(reparsed.controllers[0].scans.len(), 2);
    assert!(!contains_subslice(&cleaned, &utf16le("WORKSTATION01")));
    assert!(contains_subslice(&cleaned, &utf16le("TSQ 9610")));
}

#[test]
fn thermo_format_is_byte_complete_per_file_and_skips_roster_scan() {
    let fmt = written::format_named("thermo").expect("thermo format registered");
    assert!(fmt.classify("run.raw").is_some());
    assert!(fmt.classify("seq.sld").is_some());
    assert!(fmt.classify("other.txt").is_none());

    let raw = build_synthetic_raw(false, false, None, "");
    let cleaned = clean_single("run.raw", &raw, &["TSQ 9610"])
        .expect("byte-complete thermo format must not trigger UNLOCATED on vendor metadata");
    assert!(contains_subslice(&cleaned, &utf16le("TSQ 9610")));
}

#[test]
fn byte_injection_probe_across_every_region_is_refused_or_masked() {
    let row = build_seq_row("TBP-01", "note", "TBP-01.raw", "C:\\Data", "1");
    let sld = build_sld(4, &[row]);
    let raw = build_synthetic_raw(
        true,
        true,
        None,
        "<TripleQuadMethod><ScanTimeSeconds>0.2</ScanTimeSeconds><MethodInstType>TSQ9610</MethodInstType></TripleQuadMethod>",
    );

    let ascii_probe = b"GaoPeizhen";
    let utf16_probe = utf16le("高培珍样品");
    let cleaner = build_cleaner(&["GaoPeizhen", "高培珍"]);

    let run_probe = |file_name: &str, base: &[u8], probe: &[u8], label: &str| {
        let mut buf = base.to_vec();
        let mut off = 0usize;
        while off + probe.len() <= base.len() {
            buf[off..off + probe.len()].copy_from_slice(probe);
            if let Ok(mut res) = cleaner.files(&[(file_name, buf.as_slice())]) {
                let cleaned = res
                    .pop()
                    .and_then(|f| f.changed)
                    .unwrap_or_else(|| buf.clone());
                if contains_subslice(&cleaned, probe) {
                    let parsed = parse_document(&buf).ok();
                    let span = parsed.as_ref().and_then(|d| {
                        d.spans
                            .iter()
                            .find(|s| s.start <= off && off < s.end)
                            .copied()
                    });
                    panic!(
                        "{label} probe injected at byte {off} (0x{off:x}) of {file_name} survived unmasked and unrefused! span={span:?}"
                    );
                }
            }
            buf[off..off + probe.len()].copy_from_slice(&base[off..off + probe.len()]);
            off += 2;
        }
    };

    run_probe("seq.sld", &sld, ascii_probe, "ASCII");
    run_probe("seq.sld", &sld, &utf16_probe, "UTF-16LE Han");
    run_probe("run.raw", &raw, ascii_probe, "ASCII");
    run_probe("run.raw", &raw, &utf16_probe, "UTF-16LE Han");
}

#[test]
fn reviewer_probes_are_refused_or_masked_through_cleaner() {
    let row = build_seq_row("S1", "", "S1.raw", "C:\\D", "1");
    let clean_sld = build_sld(4, &[row]);
    let non_finnigan_raw = utf16le("by Alice Smith");
    let cleaner = build_cleaner(&["Smith", "Alice", "张三"]);
    assert!(
        cleaner
            .files(&[
                ("main.sld", clean_sld.as_slice()),
                ("other.raw", non_finnigan_raw.as_slice())
            ])
            .is_err(),
        "non-Finnigan .raw paired with valid .sld must be refused"
    );

    let comment_tsq_raw = build_synthetic_raw(
        true,
        false,
        None,
        "<TripleQuadMethod><!--张三--><ScanTimeSeconds>0.2</ScanTimeSeconds></TripleQuadMethod>",
    );
    assert!(parse_raw_document(&comment_tsq_raw).is_err());

    let analyst_tsq_raw = build_synthetic_raw(
        true,
        false,
        None,
        "<TripleQuadMethod><Analyst>Alice Smith</Analyst></TripleQuadMethod>",
    );
    assert!(parse_raw_document(&analyst_tsq_raw).is_err());

    let free_text_tsq_raw = build_synthetic_raw(
        true,
        false,
        None,
        "<TripleQuadMethod><Name>Alice Smith</Name></TripleQuadMethod>",
    );
    assert!(parse_raw_document(&free_text_tsq_raw).is_err());

    let mut trailing_gz_raw = build_synthetic_raw(true, false, None, "<TripleQuadMethod/>");
    let member = gzip_bytes(b"<TripleQuadMethod/>");
    let at = memchr::memmem::find(&trailing_gz_raw, &member).expect("TSQ8/Data gzip member");
    trailing_gz_raw[at + member.len()..at + member.len() + 11].copy_from_slice(b"Alice Smith");
    let data_entry = utf16le("Data\0");
    let size_at = memchr::memmem::find_iter(&trailing_gz_raw, &data_entry)
        .map(|e| e + 120)
        .find(|&f| trailing_gz_raw[f..f + 4] == (member.len() as u32).to_le_bytes())
        .expect("TSQ8/Data directory entry");
    trailing_gz_raw[size_at..size_at + 4]
        .copy_from_slice(&((member.len() + 11) as u32).to_le_bytes());
    assert!(
        parse_raw_document(&trailing_gz_raw)
            .is_err_and(|e| e.to_string().contains("trailing bytes after gzip member")),
        "bytes after the TSQ8/Data gzip member must be refused"
    );

    let mut zero_padded_v4 = clean_sld.clone();
    zero_padded_v4.extend_from_slice(&[0u8; 16]);
    assert!(parse_sld_document(&zero_padded_v4).is_ok());

    let mut nonzero_padded_v4 = clean_sld;
    nonzero_padded_v4.extend_from_slice(&[0u8; 15]);
    nonzero_padded_v4.push(1u8);
    assert!(parse_sld_document(&nonzero_padded_v4).is_err());

    let mut wrong_ver = build_sld(2, &[build_seq_row("S1", "", "S1.raw", "C:\\D", "1")]);
    wrong_ver[0x24..0x28].copy_from_slice(&64u32.to_le_bytes());
    assert!(parse_document(&wrong_ver).is_err());

    let mut trailing_v2 = build_sld(2, &[build_seq_row("S1", "", "S1.raw", "C:\\D", "1")]);
    trailing_v2.extend_from_slice(&[0u8; 16]);
    assert!(parse_sld_document(&trailing_v2).is_err());

    let mut trailing_raw = build_synthetic_raw(false, false, None, "");
    trailing_raw.extend_from_slice(&[0u8; 8]);
    assert!(parse_raw_document(&trailing_raw).is_err());

    let mut dirty_reserved = build_sld(2, &[build_seq_row("S1", "", "S1.raw", "C:\\D", "1")]);
    dirty_reserved[0x120] = 0x41;
    assert!(parse_sld_document(&dirty_reserved).is_err());

    let unknown_stream_raw = build_synthetic_raw(
        true,
        false,
        Some(("UnknownVendor/Blob", b"payload")),
        "<TripleQuadMethod/>",
    );
    assert!(parse_raw_document(&unknown_stream_raw).is_err());

    let mut bad_type = build_sld(2, &[build_seq_row("S1", "", "S1.raw", "C:\\D", "1")]);
    bad_type[0x22..0x24].copy_from_slice(&0x0099u16.to_le_bytes());
    assert!(parse_document(&bad_type).is_err());
}

fn replace_sii_xml(raw: &[u8], new_xml: &str) -> Vec<u8> {
    let default_sii = concat!(
        "<CmData><Server value=\"WORKSTATION01\"/>",
        "<Name value=\"CustomMethod\"/>",
        "<Property Name=\"UserName\" Value=\"AliceChemist\"/>",
        "<Property Name=\"ComputerName\" Value=\"WORKSTATION01\"/>",
        "<Property Name=\"Comment\" Value=\"测试备注\"/>",
        "<Property Name=\"Nominal\" Value=\"150.0\"/>",
        "</CmData>"
    );
    let mut out = raw.to_vec();
    let at = memchr::memmem::find(&out, default_sii.as_bytes()).expect("SiiXcalibur/Data xml");
    assert!(
        new_xml.len() <= 512,
        "replacement SII XML must fit in single 512-byte sector"
    );
    out[at..at + 512].fill(0);
    out[at..at + new_xml.len()].copy_from_slice(new_xml.as_bytes());
    let data_entry = utf16le("Data\0");
    let size_at = memchr::memmem::find_iter(&out, &data_entry)
        .map(|e| e + 120)
        .find(|&f| out[f..f + 4] == (default_sii.len() as u32).to_le_bytes())
        .expect("SiiXcalibur/Data directory entry");
    out[size_at..size_at + 4].copy_from_slice(&(new_xml.len() as u32).to_le_bytes());
    out
}

#[test]
fn re_review_xml_ole_sld_widths_and_bounds_probes() {
    let base_raw = build_synthetic_raw(
        true,
        false,
        None,
        concat!(
            "<?xml version=\"1.0\"?>",
            "<TripleQuadMethod xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" ",
            "xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">",
            "<ScanTimeSeconds xsi:nil=\"true\"/>",
            "<TripleQuadScanEvent xsi:type=\"TripleQuadMSFullScanEvent\"/>",
            "</TripleQuadMethod>"
        ),
    );
    assert!(
        clean_single("valid_ns.raw", &base_raw, &["Alice", "Smith"]).is_ok(),
        "valid TSQ8 XML declaration and xsd/xsi namespace bindings must clean cleanly"
    );

    for bad_sii in [
        "<?AliceSmith Alice Smith?><CmData/>",
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><?AliceSmith Alice Smith?><CmData/>",
        "<?xml version=\"1.0\" encoding=\"AliceSmith\"?><CmData/>",
        "<?xml version=\"1.0\" standalone=\"AliceSmith\"?><CmData/>",
        "<AliceSmith:Item xmlns:AliceSmith=\"urn:x\"/>",
        "<CmData><Item xmlns:a=\"Alice Smith\"/></CmData>",
        "<CmData><Item xmlns=\"Alice Smith\"/></CmData>",
        "<CmData><Item xmlns=\"\"/></CmData>",
        "<CmData><Item AliceSmith:Value=\"1\" xmlns:AliceSmith=\"urn:x\"/></CmData>",
        "<CmData><Item xml:lang=\"Alice Smith\"/></CmData>",
    ] {
        let probed = replace_sii_xml(&base_raw, bad_sii);
        assert!(
            parse_raw_document(&probed).is_err(),
            "SiiXcalibur/Data probe must be refused: {bad_sii}"
        );
    }

    for bad_tsq in [
        "<?AliceSmith Alice Smith?><TripleQuadMethod/>",
        "<?xml version=\"1.0\"?><?AliceSmith Alice Smith?><TripleQuadMethod/>",
        "<?xml version=\"1.0\" encoding=\"AliceSmith\"?><TripleQuadMethod/>",
        "<?xml version=\"1.0\" standalone=\"AliceSmith\"?><TripleQuadMethod/>",
        "<AliceSmith:TripleQuadMethod xmlns:AliceSmith=\"urn:x\"/>",
        "<TripleQuadMethod xmlns:a=\"Alice Smith\"/>",
        "<TripleQuadMethod xmlns=\"Alice Smith\"/>",
        "<TripleQuadMethod xmlns=\"\"/>",
        "<TripleQuadMethod xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:nil=\"Alice\"/>",
        "<TripleQuadMethod nil=\"true\"/>",
        "<TripleQuadMethod xml:lang=\"Alice Smith\"/>",
    ] {
        let probed = build_synthetic_raw(true, false, None, bad_tsq);
        assert!(
            parse_raw_document(&probed).is_err(),
            "TSQ8/Data probe must be refused: {bad_tsq}"
        );
    }

    let ole_magic = [0xD0u8, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    let ole_at = memchr::memmem::find(&base_raw, &ole_magic).expect("OLE2 header");
    let fat_sec = u32::from_le_bytes(
        base_raw[ole_at + 76..ole_at + 80]
            .try_into()
            .expect("fat_sec"),
    ) as usize;
    let fat_off = ole_at + 512 + fat_sec * 512;

    let mut spare_fatsect = base_raw.clone();
    let first_dir = u32::from_le_bytes(
        spare_fatsect[ole_at + 48..ole_at + 52]
            .try_into()
            .expect("first_dir"),
    );
    spare_fatsect[fat_off..fat_off + 4].copy_from_slice(&0xFFFF_FFFDu32.to_le_bytes());
    assert!(
        parse_raw_document(&spare_fatsect).is_err(),
        "FATSECT sector not listed in header DIFAT must be refused"
    );

    let mut difsect_probe = base_raw.clone();
    difsect_probe[fat_off..fat_off + 4].copy_from_slice(&0xFFFF_FFFCu32.to_le_bytes());
    assert!(
        parse_raw_document(&difsect_probe).is_err(),
        "DIFSECT entry when difat_cnt == 0 must be refused"
    );

    let mut bad_minifat = base_raw.clone();
    bad_minifat[ole_at + 60..ole_at + 64].copy_from_slice(&first_dir.to_le_bytes());
    assert!(
        parse_raw_document(&bad_minifat).is_err(),
        "minifat_cnt == 0 with non-ENDOFCHAIN first_minifat must be refused"
    );

    let mut bad_storage = base_raw.clone();
    let sii_entry = utf16le("SiiXcalibur\0");
    let sii_dir = memchr::memmem::find(&bad_storage, &sii_entry).expect("SiiXcalibur dir entry");
    bad_storage[sii_dir + 116..sii_dir + 120].copy_from_slice(b"Wang");
    assert!(
        parse_raw_document(&bad_storage).is_err(),
        "OLE2 storage entry with non-zero start_sector must be refused"
    );

    let mut bad_gdh_len = base_raw.clone();
    let label_needle = utf16le("Ion Source Temp Actual:");
    let label_at = memchr::memmem::find(&bad_gdh_len, &label_needle).expect("GDH label");
    bad_gdh_len[label_at - 8..label_at - 4].copy_from_slice(b"Wang");
    assert!(
        parse_raw_document(&bad_gdh_len).is_err(),
        "out-of-range GenericDataDescriptor.length for non-string type must be refused"
    );

    let mut sld_with_text_widths = build_sld(4, &[build_seq_row("S1", "", "S1.raw", "C:\\D", "1")]);
    let name_u16 = utf16le("AliceSmith");
    sld_with_text_widths[0x558..0x558 + name_u16.len()].copy_from_slice(&name_u16);
    sld_with_text_widths[0x94..0x98].copy_from_slice(b"Wang");
    let cleaned_sld = clean_single(
        "widths.sld",
        &sld_with_text_widths,
        &["Alice", "Smith", "Wang"],
    )
    .expect("Cleaner + measure::changed must accept rewritten .sld widths and audit1.value");
    assert!(
        !contains_subslice(&cleaned_sld, &name_u16),
        "UTF-16 name in .sld column widths must not ship"
    );
    assert!(
        !contains_subslice(&cleaned_sld, b"Wang"),
        "ASCII name in FileHeader.audit1.value must not ship"
    );
    assert_eq!(
        &cleaned_sld[0x558..0x582],
        &[0u8; 42],
        ".sld column widths must be rewritten to fixed default width 0"
    );
    assert_eq!(
        &cleaned_sld[0x94..0x98],
        &[0u8; 4],
        "FileHeader.audit1.value must be zeroed"
    );
    assert!(parse_sld_document(&cleaned_sld).is_ok());
    let cleaned_sld_again = clean_single("widths.sld", &cleaned_sld, &["Alice", "Smith", "Wang"])
        .expect("re-cleaning .sld must succeed");
    assert_eq!(
        cleaned_sld_again, cleaned_sld,
        "Cleaner must be idempotent on .sld"
    );

    let mut raw_with_audit1 = base_raw.clone();
    raw_with_audit1[0x94..0x98].copy_from_slice(b"Wang");
    let cleaned_raw = clean_single("audit1.raw", &raw_with_audit1, &["Wang"])
        .expect("Cleaner + measure::changed must accept zeroed .raw audit1.value");
    assert_eq!(&cleaned_raw[0x94..0x98], &[0u8; 4]);
    assert!(!contains_subslice(&cleaned_raw, b"Wang"));

    let doc_autotune = parse_raw_document(&base_raw).expect("base raw parses");
    let mut smith_doc = doc_autotune.clone();
    smith_doc
        .strings
        .push(sequency_instruments::thermo::StringField {
            extents: vec![(0, 4)],
            encoding: sequency_instruments::thermo::StringEncoding::Utf16Le,
            role: sequency_instruments::thermo::StringRole::GenericHeaderLabel,
            text: "AutoTune_SMITH_2024-01-01-00-00-00".to_owned(),
        });
    smith_doc
        .strings
        .push(sequency_instruments::thermo::StringField {
            extents: vec![(4, 8)],
            encoding: sequency_instruments::thermo::StringEncoding::Utf16Le,
            role: sequency_instruments::thermo::StringRole::GenericHeaderLabel,
            text: "AutoTune_AEI_2024-05-27-16-15-54".to_owned(),
        });
    smith_doc
        .strings
        .push(sequency_instruments::thermo::StringField {
            extents: vec![(8, 12)],
            encoding: sequency_instruments::thermo::StringEncoding::Utf16Le,
            role: sequency_instruments::thermo::StringRole::GenericHeaderLabel,
            text: "AutoTune_EI_2025-12-18-17-42-48".to_owned(),
        });
    let masked_fields = sequency_instruments::thermo::select_fields_to_mask(&base_raw, &smith_doc);
    assert!(
        masked_fields.iter().any(|f| f.start == 0 && f.end == 4),
        "AutoTune_SMITH label must be masked"
    );
    assert!(
        !masked_fields.iter().any(|f| f.start == 4 && f.end == 8),
        "AutoTune_AEI label must be kept"
    );
    assert!(
        !masked_fields.iter().any(|f| f.start == 8 && f.end == 12),
        "AutoTune_EI label must be kept"
    );
}

/// Raw files whose method streams sit in a mini stream (`MINI_STREAMS`).
fn build_mini_stream_raw(tsq_xml: &str) -> Vec<u8> {
    MINI_STREAMS.with(|m| m.set(true));
    let raw = build_synthetic_raw(true, true, None, tsq_xml);
    MINI_STREAMS.with(|m| m.set(false));
    raw
}

fn ole_word(raw: &[u8], at: usize) -> usize {
    u32::from_le_bytes(raw[at..at + 4].try_into().expect("four bytes")) as usize
}

#[test]
fn round_three_probes_are_refused_or_masked_through_cleaner() {
    const VALID_TSQ: &str =
        "<TripleQuadMethod><ScanTimeSeconds>0.2</ScanTimeSeconds></TripleQuadMethod>";
    let gbk_name = [0xD5u8, 0xC5, 0xC8, 0xFD];
    let utf16_name = utf16le("张三");
    let roster = ["zhangsan", "张三"];
    let ole_magic = [0xD0u8, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

    for (dtype, length) in [(13u32, utf16_name.clone()), (12, gbk_name.to_vec())] {
        let mut tune = 1u32.to_le_bytes().to_vec();
        tune.extend_from_slice(&dtype.to_le_bytes());
        tune.extend_from_slice(&length);
        tune.extend_from_slice(&pstr("Electron Energy:"));
        TUNE_GDH.with(|t| *t.borrow_mut() = Some(tune));
        let raw = build_synthetic_raw(true, true, None, VALID_TSQ);
        TUNE_GDH.with(|t| *t.borrow_mut() = None);
        assert!(
            parse_raw_document(&raw).is_err(),
            "TuneGDH type {dtype} length {length:02x?} with no tune records must be refused"
        );
    }

    let base_raw = build_synthetic_raw(true, false, None, VALID_TSQ);
    for sii in [
        "<CmData><Property Name=\"Nominal\" Value=\"\u{FF11}\u{FF15}\u{FF10}\"/></CmData>",
        "<CmData>\u{3000}</CmData>",
    ] {
        let probed = replace_sii_xml(&base_raw, sii);
        let cleaned = clean_single("run.raw", &probed, &roster).expect("SII XML value is masked");
        let kept = sii.trim_start_matches(|c: char| c.is_ascii());
        let kept = &kept[..kept.find(|c: char| c.is_ascii()).unwrap_or(kept.len())];
        assert!(
            !contains_subslice(&cleaned, kept.as_bytes()),
            "{sii:?} must not ship as typed"
        );
    }
    let fullwidth_tsq = build_synthetic_raw(
        true,
        false,
        None,
        "<TripleQuadMethod><ScanTimeSeconds>\u{FF10}.\u{FF12}</ScanTimeSeconds></TripleQuadMethod>",
    );
    assert!(parse_raw_document(&fullwidth_tsq).is_err());
    let doc = parse_raw_document(&base_raw).expect("base raw parses");
    let mut fullwidth_doc = doc.clone();
    fullwidth_doc
        .strings
        .push(sequency_instruments::thermo::StringField {
            extents: vec![(0, 4)],
            encoding: sequency_instruments::thermo::StringEncoding::Utf16Le,
            role: sequency_instruments::thermo::StringRole::GenericHeaderLabel,
            text: "AutoTune_AEI_\u{FF12}\u{FF10}\u{FF12}\u{FF14}-05-27-16-15-54".to_owned(),
        });
    assert!(
        sequency_instruments::thermo::select_fields_to_mask(&base_raw, &fullwidth_doc)
            .iter()
            .any(|f| f.start == 0 && f.end == 4),
        "an AutoTune label with non-ASCII digits must be masked"
    );

    let ole = memchr::memmem::find(&base_raw, &ole_magic).expect("OLE2 header");
    let dir = ole + 512 + ole_word(&base_raw, ole + 48) * 512;
    let unused = (1..12)
        .find(|&i| base_raw[dir + i * 128 + 66] == 0)
        .expect("an unused directory slot");
    let slot = dir + unused * 128;
    let mut orphan = base_raw.clone();
    let name = utf16le("Data");
    orphan[slot..slot + name.len()].copy_from_slice(&name);
    orphan[slot + 64..slot + 66].copy_from_slice(&10u16.to_le_bytes());
    orphan[slot + 66] = 2;
    orphan[slot + 67] = 1;
    orphan[slot + 68..slot + 80].fill(0xFF);
    orphan[slot + 116..slot + 120].copy_from_slice(&gbk_name);
    orphan[slot + 120..slot + 124].copy_from_slice(&utf16_name);
    assert!(
        parse_raw_document(&orphan).is_err(),
        "a stream entry outside the directory tree must be refused"
    );

    let mini_raw = build_mini_stream_raw(VALID_TSQ);
    clean_single("mini.raw", &mini_raw, &roster).expect("mini-stream method cleans");
    let ole = memchr::memmem::find(&mini_raw, &ole_magic).expect("OLE2 header");
    let minifat = ole + 512 + ole_word(&mini_raw, ole + 60) * 512;
    let free = (0..128)
        .find(|&k| ole_word(&mini_raw, minifat + 4 * k) == 0xFFFF_FFFF)
        .expect("a free MiniFAT entry");
    let mut spare = mini_raw.clone();
    spare[minifat + 4 * free..minifat + 4 * free + 4]
        .copy_from_slice(&u32::from(b'z').to_le_bytes());
    assert!(
        parse_raw_document(&spare).is_err(),
        "a MiniFAT entry no stream owns must be FREESECT"
    );

    let mut sld = build_sld(4, &[build_seq_row("S1", "", "S1.raw", "C:\\D", "1")]);
    sld[0x558..0x55C].copy_from_slice(&gbk_name);
    sld[0x55C..0x560].copy_from_slice(&utf16_name);
    let cleaned = clean_single("seq.sld", &sld, &roster).expect("widths are zeroed");
    assert_eq!(&cleaned[0x558..0x582], &[0u8; 42]);

    let mut timed_raw = base_raw.clone();
    let sample_ft = 133_500_000_000_000_000u64.to_le_bytes();
    timed_raw[dir + 100..dir + 108].copy_from_slice(&sample_ft);
    timed_raw[dir + 108..dir + 116].copy_from_slice(&sample_ft);
    let sii_dir = memchr::memmem::find(&timed_raw, &utf16le("SiiXcalibur\0")).expect("SiiXcalibur");
    timed_raw[sii_dir + 100..sii_dir + 108].copy_from_slice(&sample_ft);
    timed_raw[sii_dir + 108..sii_dir + 116].copy_from_slice(&sample_ft);
    let gz_member = gzip_bytes(VALID_TSQ.as_bytes());
    let gz_at = memchr::memmem::find(&timed_raw, &gz_member).expect("TSQ8/Data gzip");
    timed_raw[gz_at + 4..gz_at + 8].copy_from_slice(&1_700_000_000u32.to_le_bytes());
    let cleaned_timed = clean_single("timed.raw", &timed_raw, &roster)
        .expect("OLE dir ctime/mtime and TSQ8 gzip mtime must clean and pass measure::changed");
    assert_eq!(&cleaned_timed[dir + 100..dir + 116], &[0u8; 16]);
    assert_eq!(&cleaned_timed[sii_dir + 100..sii_dir + 116], &[0u8; 16]);
    assert_eq!(&cleaned_timed[gz_at + 4..gz_at + 8], &[0u8; 4]);
    assert!(parse_raw_document(&cleaned_timed).is_ok());
    let cleaned_timed_again = clean_single("timed.raw", &cleaned_timed, &roster)
        .expect("re-cleaning zeroed timestamps must be idempotent");
    assert_eq!(cleaned_timed_again, cleaned_timed);
}
