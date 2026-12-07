//! Integration tests for Agilent MassHunter binary files (`*.cd`, `*.cg`, `MSPeak.bin`, `*.stg`)
//! using synthetic fixtures only.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use sequency_instruments::masshunter::{parse_cd, parse_stg};
use sequency_instruments::ole::OLE_MAGIC;
use sequency_instruments::written::{
    self, Cleaner, PARSED, SIGNAL, Words,
    measure::{Shipped, changed},
    signal::{misfit, needs},
};

const AGILENT_HEADER_LEN: usize = 68;
const CD_TYPE: [u8; 2] = [0x00, 0x02];
const ROOT_CLSID: [u8; 16] = [
    0x06, 0x41, 0xD8, 0x47, 0x9C, 0x63, 0x6B, 0x49, 0xA3, 0xD8, 0x3C, 0x05, 0xE6, 0x8B, 0x89, 0x82,
];
const COMP_OBJ_BYTES: [u8; 92] = [
    0x01, 0x00, 0xFE, 0xFF, 0x03, 0x0A, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x06, 0x41, 0xD8, 0x47,
    0x9C, 0x63, 0x6B, 0x49, 0xA3, 0xD8, 0x3C, 0x05, 0xE6, 0x8B, 0x89, 0x82, 0x0F, 0x00, 0x00, 0x00,
    b'A', b'g', b't', b'M', b'S', b'M', b'e', b't', b'h', b'o', b'd', b'0', b'.', b'0', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x15, 0x00, 0x00, 0x00, b'A', b'g', b't', b'm', b's', b's', b'p', b'i', b'm',
    b'o', b'.', b'A', b'g', b't', b'M', b'S', b'S', b'p', b'.', b'1', 0x00, 0xF4, 0x39, 0xB2, 0x71,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const SAMPLE_INFO: &[u8] =
    b"<SampleInfo><Field><Name>Sample Name</Name><Value>S1</Value></Field></SampleInfo>";

const SYNTHETIC_XSD: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
  <xs:complexType name="ScanRecordType">
    <xs:sequence>
      <xs:element name="ScanID" type="xs:int"/>
      <xs:element name="ScanTime" type="xs:double"/>
      <xs:element name="MSLevel" type="xs:int"/>
      <xs:element name="TIC" type="xs:double"/>
      <xs:element name="CalibrationID" type="xs:int"/>
      <xs:element name="IonPolarity" type="xs:int"/>
      <xs:element name="SpectrumParamValues" type="SpectrumParamsType"/>
    </xs:sequence>
  </xs:complexType>
  <xs:complexType name="SpectrumParamsType">
    <xs:sequence>
      <xs:element name="SpectrumFormatID" type="xs:int"/>
      <xs:element name="SpectrumOffset" type="xs:long"/>
      <xs:element name="ByteCount" type="xs:int"/>
      <xs:element name="PointCount" type="xs:int"/>
    </xs:sequence>
  </xs:complexType>
</xs:schema>"#;

fn contains_han(s: &str) -> bool {
    regex::Regex::new(r"\p{Han}").is_ok_and(|re| re.is_match(s))
}

fn cleaner_with(words: &[&str]) -> Cleaner {
    let mut map = HashMap::new();
    for enc in ["utf-8", "utf-16-le"] {
        let mut patterns = Vec::new();
        for &w in words {
            let bytes = if enc == "utf-16-le" {
                w.encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>()
            } else {
                w.as_bytes().to_vec()
            };
            patterns.push((bytes, false));
        }
        map.insert(enc, Words::new(patterns));
    }
    Cleaner(map)
}

fn push_7bit_str(buf: &mut Vec<u8>, s: &str) {
    let mut n = s.len();
    loop {
        let mut b = (n & 0x7F) as u8;
        n >>= 7;
        if n != 0 {
            b |= 0x80;
        }
        buf.push(b);
        if n == 0 {
            break;
        }
    }
    buf.extend_from_slice(s.as_bytes());
}

fn synthetic_cd_and_cg(channels: &[(&str, &str, u32, usize, &str)]) -> (Vec<u8>, Vec<u8>) {
    let mut cd = vec![0u8; AGILENT_HEADER_LEN];
    cd[..2].copy_from_slice(&CD_TYPE);
    cd.extend_from_slice(&1u32.to_le_bytes());
    cd.extend_from_slice(&1014u32.to_le_bytes());
    cd.extend_from_slice(&(channels.len() as u32).to_le_bytes());

    let mut cg = vec![0u8; AGILENT_HEADER_LEN];
    cg[..2].copy_from_slice(&[0x01, 0x02]);

    for &(sig_id, desc, kind, points, unit) in channels {
        let offset = cg.len() as u64;
        push_7bit_str(&mut cd, sig_id);
        push_7bit_str(&mut cd, desc);
        cd.extend_from_slice(&kind.to_le_bytes());
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(&(points as u32).to_le_bytes());
        for v in [1u32, 2, 1, 2] {
            cd.extend_from_slice(&v.to_le_bytes());
        }
        cd.extend_from_slice(&1.0f64.to_le_bytes());
        for v in [6u32, 3, 2, 0] {
            cd.extend_from_slice(&v.to_le_bytes());
        }
        push_7bit_str(&mut cd, unit);
        cd.extend_from_slice(&1.0f64.to_le_bytes());
        for v in [6u32, 2] {
            cd.extend_from_slice(&v.to_le_bytes());
        }

        if points > 0 {
            cg.extend_from_slice(&0.0f64.to_le_bytes());
            cg.extend_from_slice(&0.005f64.to_le_bytes());
            for i in 0..points {
                cg.extend_from_slice(&((i as f64) * 1.5).to_le_bytes());
            }
        }
    }
    (cd, cg)
}

fn synthetic_msscan_and_mspeak(
    scans: &[Vec<(f64, f32)>],
    two_blocks: bool,
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut peak = vec![0u8; AGILENT_HEADER_LEN];
    peak[..2].copy_from_slice(&[0x03, 0x01]);

    let mut scan = vec![0u8; 0x60];
    scan[..2].copy_from_slice(&[0x01, 0x01]);
    scan[0x4C..0x50].copy_from_slice(&(if two_blocks { 2u32 } else { 1u32 }).to_le_bytes());
    scan[0x58..0x5C].copy_from_slice(&0x60u32.to_le_bytes());

    for (i, pts) in scans.iter().enumerate() {
        let (off, bc) = if pts.is_empty() {
            (0i64, 0i32)
        } else {
            let start = peak.len() as i64;
            for &(x, _) in pts {
                peak.extend_from_slice(&x.to_le_bytes());
            }
            for &(_, y) in pts {
                peak.extend_from_slice(&y.to_le_bytes());
            }
            (start, (pts.len() * 12) as i32)
        };
        scan.extend_from_slice(&(i as i32).to_le_bytes());
        scan.extend_from_slice(&(i as f64 * 0.1).to_le_bytes());
        scan.extend_from_slice(&1i32.to_le_bytes());
        scan.extend_from_slice(&1000.0f64.to_le_bytes());
        scan.extend_from_slice(&1i32.to_le_bytes());
        scan.extend_from_slice(&0i32.to_le_bytes());
        if two_blocks {
            scan.extend_from_slice(&1i32.to_le_bytes());
            scan.extend_from_slice(&68i64.to_le_bytes());
            scan.extend_from_slice(&24i32.to_le_bytes());
            scan.extend_from_slice(&4i32.to_le_bytes());
        }
        scan.extend_from_slice(&2i32.to_le_bytes());
        scan.extend_from_slice(&off.to_le_bytes());
        scan.extend_from_slice(&bc.to_le_bytes());
        scan.extend_from_slice(&(pts.len() as i32).to_le_bytes());
    }

    let msts = format!(
        "<TimeSegments><TimeSegment><NumOfScans>{}</NumOfScans></TimeSegment></TimeSegments>",
        scans.len()
    )
    .into_bytes();
    (scan, peak, msts)
}

fn push_valid_stg_slot(buf: &mut Vec<u8>, section: &str, slot: usize, tune_file: &str) {
    let push_bstr = |dst: &mut Vec<u8>, s: &str| {
        dst.extend_from_slice(&8u16.to_le_bytes());
        let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        dst.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            dst.extend_from_slice(&u.to_le_bytes());
        }
    };
    let push_r8_1d = |dst: &mut Vec<u8>, n: usize| {
        dst.extend_from_slice(&0x2005u16.to_le_bytes());
        dst.extend_from_slice(&1u32.to_le_bytes());
        dst.extend_from_slice(&(n as u32).to_le_bytes());
        for k in 0..n {
            dst.extend_from_slice(&((k + 1) as f64 * 10.0).to_le_bytes());
        }
    };
    let push_i2_1d = |dst: &mut Vec<u8>, vals: &[i16]| {
        dst.extend_from_slice(&0x2002u16.to_le_bytes());
        dst.extend_from_slice(&1u32.to_le_bytes());
        dst.extend_from_slice(&(vals.len() as u32).to_le_bytes());
        for v in vals {
            dst.extend_from_slice(&v.to_le_bytes());
        }
    };
    let push_i4_1d = |dst: &mut Vec<u8>, vals: &[i32]| {
        dst.extend_from_slice(&0x2003u16.to_le_bytes());
        dst.extend_from_slice(&1u32.to_le_bytes());
        dst.extend_from_slice(&(vals.len() as u32).to_le_bytes());
        for v in vals {
            dst.extend_from_slice(&v.to_le_bytes());
        }
    };

    match (section, slot) {
        (
            "t1",
            8
            | 43
            | 49
            | 55
            | 76
            | 88
            | 98
            | 185
            | 186
            | 202..=205
            | 207..=209
            | 235
            | 236
            | 251
            | 264
            | 277..=279,
        )
        | ("t2", 6 | 24 | 26..=29 | 41 | 117..=119) => buf.extend_from_slice(&0u16.to_le_bytes()),
        (
            "t1",
            15 | 20 | 21 | 24 | 25 | 29 | 30 | 35 | 36 | 110 | 115 | 119 | 137 | 144 | 149 | 210
            | 233 | 246 | 252 | 270,
        )
        | ("t2", 5 | 40 | 96)
        | ("tail", 3 | 4 | 6) => {
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&0i16.to_le_bytes());
        }
        ("t1", 28 | 94 | 128) | ("t2", 12 | 35 | 78 | 110) => {
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&1i16.to_le_bytes());
        }
        ("t1", 18) | ("t2", 92) => {
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&2i16.to_le_bytes());
        }
        ("t1", 19 | 117) => {
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&11i16.to_le_bytes());
        }
        ("tail", 1 | 2) => {
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&(-1i16).to_le_bytes());
        }
        ("t1", 265 | 274) | ("t2", 84 | 111 | 116) | ("tail", 12) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&0i32.to_le_bytes());
        }
        ("t1", 272) | ("t2", 14 | 77) | ("tail", 0 | 11) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&1i32.to_le_bytes());
        }
        ("t1", 275) | ("tail", 9 | 10) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&(-1i32).to_le_bytes());
        }
        ("t1", 276) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&3i32.to_le_bytes());
        }
        ("t1", 261) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&10i32.to_le_bytes());
        }
        ("t1", 170) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&1000i32.to_le_bytes());
        }
        ("t1", 109 | 143 | 171) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&2000i32.to_le_bytes());
        }
        ("t2", 3 | 36 | 38) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&2i32.to_le_bytes());
        }
        ("t2", 112) => {
            buf.extend_from_slice(&3u16.to_le_bytes());
            buf.extend_from_slice(&20i32.to_le_bytes());
        }
        ("t1", 44 | 96 | 150 | 162) | ("t2", 13 | 37 | 76 | 83 | 89..=91 | 100 | 101) => {
            buf.extend_from_slice(&11u16.to_le_bytes());
            buf.extend_from_slice(&(-1i16).to_le_bytes());
        }
        ("t1", 37) => push_bstr(buf, tune_file),
        ("t1", 118) => push_bstr(buf, "None"),
        ("t1", 255) => push_bstr(buf, "N2"),
        ("t1", 273) => push_bstr(buf, "G6530A"),
        ("tail", 5) => push_bstr(buf, "TIC"),
        ("t1", 180) => push_i4_1d(buf, &[0, 0]),
        ("t2", 0 | 23) => push_i2_1d(buf, &[0]),
        ("t2", 22 | 25) => push_i2_1d(buf, &[1]),
        ("t2", 51) => push_i2_1d(buf, &[0, 1, 4]),
        ("t2", 21) => push_i4_1d(buf, &[9652]),
        ("t2", 46) => push_i4_1d(buf, &[1]),
        (
            "t1",
            212
            | 213
            | 214
            | 215
            | 217
            | 219
            | 221..=225
            | 229
            | 231
            | 232
            | 234
            | 237..=245
            | 249
            | 253
            | 254
            | 268
            | 269,
        )
        | ("t2", 18..=20 | 30 | 45 | 47..=50 | 54 | 74 | 95 | 97 | 98 | 102..=107 | 115) => {
            push_r8_1d(buf, 1)
        }
        ("t1", 216 | 218 | 220 | 226..=228 | 230) => push_r8_1d(buf, 2),
        ("t1", 78..=81 | 83 | 129..=136 | 138 | 139 | 145..=147) | ("t2", 79..=82) => {
            push_r8_1d(buf, 3);
        }
        ("t1", 141 | 142 | 197 | 198) => push_r8_1d(buf, 6),
        ("tail", 13 | 14) => {
            buf.extend_from_slice(&0x2005u16.to_le_bytes());
            buf.extend_from_slice(&2u32.to_le_bytes());
            buf.extend_from_slice(&2u32.to_le_bytes());
            buf.extend_from_slice(&2u32.to_le_bytes());
            for v in [-1.0f64, -1.0, 100.0, 1000.0] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        _ => {
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&(slot as f64).to_le_bytes());
        }
    }
}

fn synthetic_stg_with_overrides(
    tune_file: &str,
    free_payload: Option<&[u8]>,
    overrides: &[(&str, usize, &[u8])],
) -> Vec<u8> {
    let mut ms = Vec::new();
    for v in [1u32, 0, 1, 280, 4, 1, 1, 120, 2004, 11, 30, 14, 20, 0] {
        ms.extend_from_slice(&v.to_le_bytes());
    }
    let write_slot = |dst: &mut Vec<u8>, sec: &str, slot: usize| {
        if let Some((_, _, raw)) = overrides
            .iter()
            .find(|&&(s, idx, _)| s == sec && idx == slot)
        {
            dst.extend_from_slice(raw);
        } else {
            push_valid_stg_slot(dst, sec, slot, tune_file);
        }
    };
    ms.extend_from_slice(&280u32.to_le_bytes());
    ms.extend_from_slice(&1u32.to_le_bytes());
    ms.extend_from_slice(&0.0f64.to_le_bytes());
    for slot in 0..280usize {
        write_slot(&mut ms, "t1", slot);
    }
    ms.extend_from_slice(&120u32.to_le_bytes());
    ms.extend_from_slice(&1u32.to_le_bytes());
    ms.extend_from_slice(&0.0f64.to_le_bytes());
    for slot in 0..120usize {
        write_slot(&mut ms, "t2", slot);
    }
    for slot in 0..15usize {
        write_slot(&mut ms, "tail", slot);
    }

    let sec = 512usize;
    let ms_secs = ms.len().div_ceil(sec);
    let total_secs = 4 + ms_secs + usize::from(free_payload.is_some());
    let mut out = vec![0u8; (total_secs + 1) * sec];
    out[..8].copy_from_slice(&OLE_MAGIC);
    out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
    out[26..28].copy_from_slice(&0x0003u16.to_le_bytes());
    out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    out[30..32].copy_from_slice(&9u16.to_le_bytes());
    out[32..34].copy_from_slice(&6u16.to_le_bytes());
    out[44..48].copy_from_slice(&1u32.to_le_bytes());
    out[48..52].copy_from_slice(&1u32.to_le_bytes());
    out[56..60].copy_from_slice(&4096u32.to_le_bytes());
    out[60..64].copy_from_slice(&2u32.to_le_bytes());
    out[64..68].copy_from_slice(&1u32.to_le_bytes());
    out[68..72].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
    out[76..80].copy_from_slice(&0u32.to_le_bytes());
    for i in 1..109 {
        out[76 + i * 4..80 + i * 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    }

    let mut fat = [0xFFFF_FFFFu32; 128];
    fat[0] = 0xFFFF_FFFD;
    fat[1] = 0xFFFF_FFFE;
    fat[2] = 0xFFFF_FFFE;
    fat[3] = 0xFFFF_FFFE;
    for i in 0..ms_secs {
        fat[4 + i] = if i + 1 == ms_secs {
            0xFFFF_FFFE
        } else {
            (4 + i + 1) as u32
        };
    }
    for (i, v) in fat.iter().enumerate() {
        out[sec + i * 4..sec + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }

    let write_dir =
        |slot: &mut [u8], name: &str, et: u8, r: u32, c: u32, clsid: [u8; 16], s: u32, sz: u32| {
            if et != 0 {
                let u: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                for (k, ch) in u.iter().enumerate() {
                    slot[k * 2..k * 2 + 2].copy_from_slice(&ch.to_le_bytes());
                }
                slot[64..66].copy_from_slice(&((u.len() * 2) as u16).to_le_bytes());
                slot[67] = 1;
            }
            slot[66] = et;
            slot[68..72].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            slot[72..76].copy_from_slice(&r.to_le_bytes());
            slot[76..80].copy_from_slice(&c.to_le_bytes());
            slot[80..96].copy_from_slice(&clsid);
            slot[116..120].copy_from_slice(&s.to_le_bytes());
            slot[120..124].copy_from_slice(&sz.to_le_bytes());
        };
    let dir = 2 * sec;
    write_dir(
        &mut out[dir..dir + 128],
        "Root Entry",
        5,
        0xFFFF_FFFF,
        1,
        ROOT_CLSID,
        3,
        128,
    );
    out[dir + 108..dir + 116].copy_from_slice(&0x01DB_0000_0000_0000u64.to_le_bytes());
    write_dir(
        &mut out[dir + 128..dir + 256],
        "\x01CompObj",
        2,
        2,
        0xFFFF_FFFF,
        [0; 16],
        0,
        92,
    );
    write_dir(
        &mut out[dir + 256..dir + 384],
        "MSMETHOD",
        2,
        0xFFFF_FFFF,
        0xFFFF_FFFF,
        [0; 16],
        4,
        ms.len() as u32,
    );
    write_dir(
        &mut out[dir + 384..dir + 512],
        "",
        0,
        0xFFFF_FFFF,
        0xFFFF_FFFF,
        [0; 16],
        0,
        0,
    );

    let mf = 3 * sec;
    let mut mfat = [0xFFFF_FFFFu32; 128];
    mfat[0] = 1;
    mfat[1] = 0xFFFF_FFFE;
    for (i, v) in mfat.iter().enumerate() {
        out[mf + i * 4..mf + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    out[4 * sec..4 * sec + COMP_OBJ_BYTES.len()].copy_from_slice(&COMP_OBJ_BYTES);
    out[5 * sec..5 * sec + ms.len()].copy_from_slice(&ms);
    if let Some(payload) = free_payload {
        let foff = (5 + ms_secs) * sec;
        let n = payload.len().min(sec);
        out[foff..foff + n].copy_from_slice(&payload[..n]);
    }
    out
}

fn synthetic_stg(tune_file: &str, free_payload: Option<&[u8]>) -> Vec<u8> {
    synthetic_stg_with_overrides(tune_file, free_payload, &[])
}

#[test]
fn registry_classifies_masshunter_binary_files_and_marks_cd_and_stg_byte_complete() {
    let fmt = written::format_named("masshunter").unwrap();
    assert_eq!(fmt.kind("r.d/acqdata/test.m/191_1.stg"), Some(PARSED));
    assert_eq!(fmt.kind("r.d/acqdata/vwd1.cd"), Some(PARSED));
    assert_eq!(fmt.kind("r.d/acqdata/vwd1.cg"), Some(SIGNAL));
    assert_eq!(fmt.kind("r.d/acqdata/mspeak.bin"), Some(SIGNAL));
    assert!(fmt.classify("r.d/acqdata/test.m/191_1.stg").is_some());
    assert!(fmt.classify("r.d/acqdata/vwd1.cd").is_some());
    assert!(fmt.classify("r.d/acqdata/sample_info.xml").is_some());
    assert!(fmt.classify("r.d/results/qual/qualresult.bin").is_some());
}

#[test]
fn cg_signal_layout_validates_against_both_original_and_cleaned_cd() {
    let (cd, cg) = synthetic_cd_and_cg(&[
        ("A", " 压力", 2, 10, "bar"),
        ("B", "Wavelength=254 nm", 1, 25, "mAU"),
    ]);
    assert_eq!(
        needs("masshunter", "R.d/AcqData/VWD1.cg"),
        ["r.d/acqdata/vwd1.cd"]
    );
    assert_eq!(
        misfit(
            "masshunter",
            "R.d/AcqData/VWD1.cg",
            &cg,
            &[("R.d/AcqData/VWD1.cd", &cd)]
        ),
        None
    );

    let cleaner = cleaner_with(&[]);
    let cleaned = cleaner
        .files(&[
            ("R.d/AcqData/sample_info.xml", SAMPLE_INFO),
            ("R.d/AcqData/VWD1.cd", cd.as_slice()),
        ])
        .unwrap();
    let cd_clean = cleaned[1].changed.as_deref().unwrap();
    let reparsed_cd = parse_cd(cd_clean).unwrap();
    assert!(reparsed_cd.string_texts().all(|s| !contains_han(s)));
    assert_eq!(
        misfit(
            "masshunter",
            "R.d/AcqData/VWD1.cg",
            &cg,
            &[("R.d/AcqData/VWD1.cd", cd_clean)]
        ),
        None
    );

    let trailing = [&cg[..], &[0u8]].concat();
    let m = misfit(
        "masshunter",
        "R.d/AcqData/VWD1.cg",
        &trailing,
        &[("R.d/AcqData/VWD1.cd", &cd)],
    )
    .unwrap();
    assert_eq!((m.class, m.at), ("*.cg", cg.len()));

    let mut bad_hdr = cg.clone();
    bad_hdr[1] = 0x09;
    let m = misfit(
        "masshunter",
        "R.d/AcqData/VWD1.cg",
        &bad_hdr,
        &[("R.d/AcqData/VWD1.cd", &cd)],
    )
    .unwrap();
    assert_eq!((m.class, m.at), ("*.cg", 1));

    let m = misfit("masshunter", "R.d/AcqData/VWD1.cg", &cg, &[]).unwrap();
    assert_eq!((m.class, m.at), ("*.cg", 68));
}

#[test]
fn mspeak_signal_layout_validates_one_and_two_block_indexes_including_empty_scans() {
    for two_blocks in [false, true] {
        let (scan, peak, msts) = synthetic_msscan_and_mspeak(
            &[
                vec![(100.5, 10.0), (200.25, 25.0)],
                vec![],
                vec![(350.0, 50.0)],
            ],
            two_blocks,
        );
        let beside = [
            ("r.d/AcqData/MSScan.bin", scan.as_slice()),
            ("r.d/AcqData/MSScan.xsd", SYNTHETIC_XSD),
            ("r.d/AcqData/MSTS.xml", msts.as_slice()),
        ];
        assert_eq!(
            needs("masshunter", "r.d/AcqData/MSPeak.bin"),
            [
                "r.d/acqdata/msscan.bin",
                "r.d/acqdata/msscan.xsd",
                "r.d/acqdata/msts.xml",
            ]
        );
        assert_eq!(
            misfit("masshunter", "r.d/AcqData/MSPeak.bin", &peak, &beside),
            None
        );

        let extra = [&peak[..], &[0u8; 12]].concat();
        let m = misfit("masshunter", "r.d/AcqData/MSPeak.bin", &extra, &beside).unwrap();
        assert_eq!((m.class, m.at), ("MSPeak.bin", peak.len()));

        let mut bad_hdr = peak.clone();
        bad_hdr[0] = 0x02;
        let m = misfit("masshunter", "r.d/AcqData/MSPeak.bin", &bad_hdr, &beside).unwrap();
        assert_eq!((m.class, m.at), ("MSPeak.bin", 0));
    }
}

/// Verifies that `Cleaner` masks Chinese `TuneFile` strings and stale UTF-16LE Chinese bytes in
/// unallocated `*.stg` sectors using UTF-16LE `X\0` code units (never `58 58` / U+5858), passes
/// `measure::changed`, and is idempotent on a second pass.
#[test]
fn cleaner_masks_chinese_tune_file_and_free_sector_without_u5858() {
    let stale_han_utf16: Vec<u8> = "测试人员王伟调谐文件"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let stg = synthetic_stg("测试方法一.tun", Some(&stale_han_utf16));
    let cleaner = cleaner_with(&["测试方法一", "王伟"]);
    let files = [
        ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
        ("r.d/AcqData/test.m/191_1.stg", stg.as_slice()),
    ];
    let cleaned = cleaner.files(&files).unwrap();
    let stg_clean = cleaned[1].changed.as_deref().unwrap();

    let reparsed = parse_stg(stg_clean).unwrap();
    let tune_files: Vec<&str> = reparsed.tune_files().collect();
    assert_eq!(tune_files, ["XXXXXXXXX"]);
    assert!(reparsed.string_texts().all(|s| !contains_han(s)));

    let free_sector = &stg_clean[stg_clean.len() - 512..];
    for &[lo, hi] in free_sector.as_chunks::<2>().0 {
        assert_eq!(hi, 0);
        assert!(lo == b'X' || lo == 0);
    }
    assert!(free_sector.starts_with(b"X\0X\0X\0X\0"));

    let shipped = vec![
        Shipped {
            lab_path: files[0].0,
            lab: files[0].1,
            path: files[0].0,
            input: files[0].1,
            copy: cleaned[0].changed.as_deref(),
            translated: Vec::new(),
        },
        Shipped {
            lab_path: files[1].0,
            lab: files[1].1,
            path: files[1].0,
            input: files[1].1,
            copy: Some(stg_clean),
            translated: Vec::new(),
        },
    ];
    assert!(changed(&shipped).unwrap().is_empty());

    let second = cleaner
        .files(&[
            ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
            ("r.d/AcqData/test.m/191_1.stg", stg_clean),
        ])
        .unwrap();
    assert!(second[1].changed.is_none());
}

/// Verifies that `Cleaner` masks `*.stg` and `*.cd` by field without running `UNLOCATED`, passes
/// `measure::changed`, and still enforces `UNLOCATED` on MassHunter XML files.
#[test]
fn cleaner_masks_stg_and_cd_without_name_scan_and_passes_measure_changed() {
    let (cd, _cg) = synthetic_cd_and_cg(&[
        ("A", " 压力", 2, 10, "bar"),
        ("VWD: 样品强度", " 样品强度", 2, 5, "计数"),
    ]);
    let stg = synthetic_stg(
        "TOFMassCalibration-3200mzRange.tun",
        Some(b"stale deleted operator bytes"),
    );

    let cleaner = cleaner_with(&["TOFMassCalibration", "bar", "G6530A"]);
    let files = [
        ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
        ("r.d/AcqData/VWD1.cd", cd.as_slice()),
        ("r.d/AcqData/test.m/191_1.stg", stg.as_slice()),
    ];
    let cleaned = cleaner.files(&files).unwrap();
    let cd_clean = cleaned[1].changed.as_deref().unwrap();
    let stg_clean = cleaned[2].changed.as_deref().unwrap();

    assert!(parse_cd(cd_clean).is_ok());
    assert!(parse_stg(stg_clean).is_ok());

    let shipped = vec![
        Shipped {
            lab_path: files[0].0,
            lab: files[0].1,
            path: files[0].0,
            input: files[0].1,
            copy: cleaned[0].changed.as_deref(),
            translated: Vec::new(),
        },
        Shipped {
            lab_path: files[1].0,
            lab: files[1].1,
            path: files[1].0,
            input: files[1].1,
            copy: Some(cd_clean),
            translated: Vec::new(),
        },
        Shipped {
            lab_path: files[2].0,
            lab: files[2].1,
            path: files[2].0,
            input: files[2].1,
            copy: Some(stg_clean),
            translated: Vec::new(),
        },
    ];
    assert!(changed(&shipped).unwrap().is_empty());

    let xml_with_name = b"<SampleInfo><Extra>TOFMassCalibration</Extra></SampleInfo>";
    let Err(err) = cleaner.files(&[("r.d/AcqData/sample_info.xml", xml_with_name.as_slice())])
    else {
        panic!("expected UNREADABLE error for unknown XML element");
    };
    assert!(matches!(err, written::Error::Refused(written::UNREADABLE)));
}

/// Verifies that `Cleaner` fails closed on every OLE2 smuggling probe in `*.stg` files.
#[test]
fn cleaner_refuses_stg_ole_smuggling_probes() {
    let base = synthetic_stg("TOFMassCalibration-3200mzRange.tun", None);
    let sec = 512usize;
    let dir_off = 2 * sec;
    let mf_off = 3 * sec;
    let cleaner = cleaner_with(&["WangWei"]);

    let assert_refused = |probe: &[u8]| {
        assert!(parse_stg(probe).is_err());
        let Err(err) = cleaner.files(&[
            ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
            ("r.d/AcqData/test.m/191_1.stg", probe),
        ]) else {
            panic!("expected Cleaner to refuse tampered *.stg");
        };
        assert!(matches!(err, written::Error::Refused(written::UNREADABLE)));
    };

    let mut bad_color = base.clone();
    bad_color[dir_off + 256 + 67] = b'W';
    assert_refused(&bad_color);

    let mut bad_left_ascii = base.clone();
    bad_left_ascii[dir_off + 256 + 68..dir_off + 256 + 80].copy_from_slice(b"WangWeiSmith");
    assert_refused(&bad_left_ascii);

    let mut bad_left_han = base.clone();
    let han4: Vec<u8> = "测试".encode_utf16().flat_map(u16::to_le_bytes).collect();
    bad_left_han[dir_off + 256 + 68..dir_off + 256 + 72].copy_from_slice(&han4);
    assert_refused(&bad_left_han);

    let mut bad_root_mtime = base.clone();
    bad_root_mtime[dir_off + 108..dir_off + 116].copy_from_slice(b"WangWei!");
    assert_refused(&bad_root_mtime);

    let mut bad_root_mtime_han = base.clone();
    let han8: Vec<u8> = "测试文件"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    bad_root_mtime_han[dir_off + 108..dir_off + 116].copy_from_slice(&han8);
    assert_refused(&bad_root_mtime_han);

    let mut extra_mini_sec = synthetic_stg("TOFMassCalibration-3200mzRange.tun", Some(b"WangWei!"));
    let extra_sec = ((extra_mini_sec.len() / sec) - 2) as u32;
    extra_mini_sec[sec + 3 * 4..sec + 4 * 4].copy_from_slice(&extra_sec.to_le_bytes());
    extra_mini_sec[sec + (extra_sec as usize) * 4..sec + (extra_sec as usize + 1) * 4]
        .copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
    assert_refused(&extra_mini_sec);

    let mut bad_unused_minifat = base.clone();
    bad_unused_minifat[dir_off + 120..dir_off + 124].copy_from_slice(&512u32.to_le_bytes());
    bad_unused_minifat[mf_off + 8..mf_off + 16].copy_from_slice(b"WangWei!");
    assert_refused(&bad_unused_minifat);

    let mut bad_fat_self = base.clone();
    bad_fat_self[sec..sec + 4].copy_from_slice(b"Wang");
    assert_refused(&bad_fat_self);

    let mut second_root = base.clone();
    let root_copy = second_root[dir_off..dir_off + 128].to_vec();
    second_root[dir_off + 384..dir_off + 512].copy_from_slice(&root_copy);
    second_root[dir_off + 384 + 108..dir_off + 384 + 116].copy_from_slice(b"WangWei!");
    assert_refused(&second_root);
}

/// Verifies that `Cleaner` enforces per-slot VARTYPE and closed-value pinning across `MSMETHOD`,
/// rejects UTF-32/UTF-16 smuggling in SAFEARRAYs, masks text in the low 6 bytes of `Root Entry`
/// `mtime`, and refuses `.cd` device/scale smuggling.
#[test]
fn cleaner_enforces_stg_slot_schema_safearrays_mtime_and_cd_pins() {
    let cleaner = cleaner_with(&["WangWei", "WangWe", "Wang", "Li"]);
    let assert_stg_refused = |probe: &[u8]| {
        assert!(parse_stg(probe).is_err());
        let Err(err) = cleaner.files(&[
            ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
            ("r.d/AcqData/test.m/191_1.stg", probe),
        ]) else {
            panic!("expected Cleaner to refuse smuggled *.stg");
        };
        assert!(matches!(err, written::Error::Refused(written::UNREADABLE)));
    };
    let with_override = |sec: &str, slot: usize, raw: &[u8]| {
        synthetic_stg_with_overrides(
            "TOFMassCalibration-3200mzRange.tun",
            None,
            &[(sec, slot, raw)],
        )
    };

    let valid_r8 = [&5u16.to_le_bytes()[..], &1.0f64.to_le_bytes()].concat();
    let empty_vt = 0u16.to_le_bytes();

    assert_stg_refused(&with_override("t1", 8, &valid_r8));
    assert_stg_refused(&with_override("t1", 15, &valid_r8));
    assert_stg_refused(&with_override("t1", 265, &valid_r8));
    assert_stg_refused(&with_override("t1", 44, &valid_r8));
    assert_stg_refused(&with_override("t1", 0, &empty_vt));
    assert_stg_refused(&with_override("t1", 78, &empty_vt));

    let opt_empty = with_override("t1", 141, &empty_vt);
    assert!(parse_stg(&opt_empty).is_ok());

    let bad_i2_enum = [&2u16.to_le_bytes()[..], &2i16.to_le_bytes()].concat();
    assert_stg_refused(&with_override("t1", 15, &bad_i2_enum));

    let bad_i4_enum = [&3u16.to_le_bytes()[..], &1i32.to_le_bytes()].concat();
    assert_stg_refused(&with_override("t1", 265, &bad_i4_enum));

    let mut li_utf32_2 = Vec::new();
    li_utf32_2.extend_from_slice(&0x2003u16.to_le_bytes());
    li_utf32_2.extend_from_slice(&1u32.to_le_bytes());
    li_utf32_2.extend_from_slice(&2u32.to_le_bytes());
    li_utf32_2.extend_from_slice(&76i32.to_le_bytes());
    li_utf32_2.extend_from_slice(&105i32.to_le_bytes());
    assert_stg_refused(&with_override("t1", 180, &li_utf32_2));
    assert_stg_refused(&with_override("t2", 46, &li_utf32_2));

    let mut li_utf32_1 = Vec::new();
    li_utf32_1.extend_from_slice(&0x2003u16.to_le_bytes());
    li_utf32_1.extend_from_slice(&1u32.to_le_bytes());
    li_utf32_1.extend_from_slice(&1u32.to_le_bytes());
    li_utf32_1.extend_from_slice(&76i32.to_le_bytes());
    assert_stg_refused(&with_override("t2", 21, &li_utf32_1));

    let mut good_slot141 = Vec::new();
    good_slot141.extend_from_slice(&0x2005u16.to_le_bytes());
    good_slot141.extend_from_slice(&1u32.to_le_bytes());
    good_slot141.extend_from_slice(&6u32.to_le_bytes());
    for v in [112.9f64, 301.9, 601.9, 1033.9, 1633.9, 2233.9] {
        good_slot141.extend_from_slice(&v.to_le_bytes());
    }

    let utf16_name: Vec<u8> = "WangWei"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();

    let mut probe_r8_arr = good_slot141.clone();
    probe_r8_arr[10..10 + utf16_name.len()].copy_from_slice(&utf16_name);
    assert_stg_refused(&with_override("t1", 141, &probe_r8_arr));

    let mut probe_i2_512 = Vec::new();
    probe_i2_512.extend_from_slice(&0x2002u16.to_le_bytes());
    probe_i2_512.extend_from_slice(&1u32.to_le_bytes());
    probe_i2_512.extend_from_slice(&512u32.to_le_bytes());
    probe_i2_512.extend_from_slice(&utf16_name);
    probe_i2_512.resize(probe_i2_512.len() + 1024 - utf16_name.len(), 0);
    assert_stg_refused(&with_override("t1", 141, &probe_i2_512));

    let mut probe_bool_arr = probe_i2_512.clone();
    probe_bool_arr[..2].copy_from_slice(&0x200Bu16.to_le_bytes());
    assert_stg_refused(&with_override("t1", 141, &probe_bool_arr));

    assert_stg_refused(&with_override("t1", 140, &good_slot141));

    let mut probe_bad_t2_i2_arr = Vec::new();
    probe_bad_t2_i2_arr.extend_from_slice(&0x2002u16.to_le_bytes());
    probe_bad_t2_i2_arr.extend_from_slice(&1u32.to_le_bytes());
    probe_bad_t2_i2_arr.extend_from_slice(&1u32.to_le_bytes());
    probe_bad_t2_i2_arr.extend_from_slice(&b"Wa"[..]);
    assert_stg_refused(&with_override("t2", 0, &probe_bad_t2_i2_arr));

    let mut low6_mtime = synthetic_stg("TOFMassCalibration-3200mzRange.tun", None);
    let mtime_off = 2 * 512 + 108;
    low6_mtime[mtime_off..mtime_off + 6].copy_from_slice(b"WangWe");
    low6_mtime[mtime_off + 6..mtime_off + 8].copy_from_slice(&[0xDB, 0x01]);
    let files = [
        ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
        ("r.d/AcqData/test.m/191_1.stg", low6_mtime.as_slice()),
    ];
    let cleaned = cleaner.files(&files).unwrap();
    let stg_clean = cleaned[1].changed.as_deref().unwrap();
    assert_eq!(&stg_clean[mtime_off..mtime_off + 8], b"X\0X\0X\0X\0");
    assert!(parse_stg(stg_clean).is_ok());
    let shipped = vec![
        Shipped {
            lab_path: files[0].0,
            lab: files[0].1,
            path: files[0].0,
            input: files[0].1,
            copy: cleaned[0].changed.as_deref(),
            translated: Vec::new(),
        },
        Shipped {
            lab_path: files[1].0,
            lab: files[1].1,
            path: files[1].0,
            input: files[1].1,
            copy: Some(stg_clean),
            translated: Vec::new(),
        },
    ];
    assert!(changed(&shipped).unwrap().is_empty());
    let second = cleaner
        .files(&[
            ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
            ("r.d/AcqData/test.m/191_1.stg", stg_clean),
        ])
        .unwrap();
    assert!(second[1].changed.is_none());

    let (cd_base, _cg) = synthetic_cd_and_cg(&[("A", " Flow", 2, 10, "mL/min")]);
    let assert_cd_refused = |probe: &[u8]| {
        assert!(parse_cd(probe).is_err());
        let Err(err) = cleaner.files(&[
            ("r.d/AcqData/sample_info.xml", SAMPLE_INFO),
            ("r.d/AcqData/VWD1.cd", probe),
        ]) else {
            panic!("expected Cleaner to refuse smuggled *.cd");
        };
        assert!(matches!(err, written::Error::Refused(written::UNREADABLE)));
    };

    let mut bad_dev = cd_base.clone();
    bad_dev[72..76].copy_from_slice(b"Wang");
    assert_cd_refused(&bad_dev);

    let xscale_off = 80 + 2 + 6 + 4 + 8 + 4 + 16;
    let mut bad_xscale = cd_base.clone();
    bad_xscale[xscale_off..xscale_off + 8].copy_from_slice(&2.0f64.to_le_bytes());
    assert_cd_refused(&bad_xscale);

    let yscale_off = xscale_off + 8 + 16 + 7;
    let mut bad_yscale = cd_base.clone();
    bad_yscale[yscale_off..yscale_off + 8].copy_from_slice(&2.0f64.to_le_bytes());
    assert_cd_refused(&bad_yscale);
}
