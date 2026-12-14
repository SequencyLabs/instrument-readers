pub(crate) const HEADER_LEN: usize = 304;

pub(crate) fn spa(title: &[u8], blocks: &[(u8, u8, &[u8])]) -> Vec<u8> {
    let mut out = vec![0u8; HEADER_LEN + blocks.len() * 16];
    out[0..20].copy_from_slice(b"Spectral Data File\r\n");
    out[30..30 + title.len()].copy_from_slice(title);
    out[286..292].copy_from_slice(b"\x1a\x00\x01\x00\xca\x03");
    out[292..294].copy_from_slice(&1u16.to_le_bytes());
    out[294..296].copy_from_slice(&u16::try_from(blocks.len()).unwrap().to_le_bytes());
    out[296..300].copy_from_slice(&3_950_000_000u32.to_le_bytes());
    out[300..304].copy_from_slice(&2u32.to_le_bytes());
    for (i, &(key, sub, payload)) in blocks.iter().enumerate() {
        let base = HEADER_LEN + i * 16;
        let offset = u32::try_from(out.len()).unwrap();
        out[base] = key;
        out[base + 1] = sub;
        out[base + 2..base + 6].copy_from_slice(&offset.to_le_bytes());
        out[base + 6..base + 10]
            .copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        out.extend_from_slice(payload);
    }
    out
}

pub(crate) fn key2(n: u32, y_code: u8, first: f32, last: f32) -> Vec<u8> {
    let mut h = vec![0u8; 140];
    h[4..8].copy_from_slice(&n.to_le_bytes());
    h[8] = 1;
    h[12] = y_code;
    h[16..20].copy_from_slice(&first.to_le_bytes());
    h[20..24].copy_from_slice(&last.to_le_bytes());
    h
}
