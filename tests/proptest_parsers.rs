//! Property-based fuzzing for all public parsers and cleaners in `sequency-instruments`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{
    be32, build_compound_file, build_zip, clean_mnova_document, encode_utf16le, mask_placed_values,
    mnova_file_entry, mnova_row, qt,
};
use proptest::prelude::*;
use sequency_instruments::andi;
use sequency_instruments::bruker;
use sequency_instruments::chemstation;
use sequency_instruments::chromeleon;
use sequency_instruments::detect;
use sequency_instruments::masshunter::{self, MassHunterBinner, MassHunterScan};
use sequency_instruments::mnova;
use sequency_instruments::netcdf::NetCdfFile;
use sequency_instruments::newstyle;
use sequency_instruments::ole::{self, OleFile};
use sequency_instruments::omnic;
use sequency_instruments::openlab;
use sequency_instruments::shimadzu;
use sequency_instruments::thermo;
use sequency_instruments::types::minmax_bins;
use sequency_instruments::uvspe;
use sequency_instruments::uvtext;
use sequency_instruments::waters::{self, WatersBundleFile};
use sequency_instruments::written;
use sequency_instruments::zip_archive::ZipArchive;

fn fast_config(cases: u32) -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(cases);
    ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(cases)
    }
}

fn ascii_string(
    alphabet: &'static [u8],
    len: std::ops::RangeInclusive<usize>,
) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(alphabet), len)
        .prop_map(|bytes| String::from_utf8(bytes).unwrap())
}

fn interesting_u32() -> impl Strategy<Value = u32> {
    prop_oneof![
        Just(0u32),
        Just(1u32),
        Just(0x7FFF_FFFFu32),
        Just(0xFFFF_FFFEu32),
        Just(0xFFFF_FFFFu32),
        any::<u32>(),
    ]
}

#[derive(Debug, Clone)]
enum Mutation {
    FlipByte { pos: usize, mask: u8 },
    SetByte { pos: usize, val: u8 },
    Truncate { len: usize },
    DeleteRange { pos: usize, count: usize },
    InsertBytes { pos: usize, bytes: Vec<u8> },
    OverwriteU32Be { pos: usize, val: u32 },
    OverwriteU32Le { pos: usize, val: u32 },
}

fn mutation_strategy() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<usize>(), 1u8..=255u8).prop_map(|(pos, mask)| Mutation::FlipByte { pos, mask }),
        (any::<usize>(), any::<u8>()).prop_map(|(pos, val)| Mutation::SetByte { pos, val }),
        (0usize..4096).prop_map(|len| Mutation::Truncate { len }),
        (any::<usize>(), 1usize..32).prop_map(|(pos, count)| Mutation::DeleteRange { pos, count }),
        (any::<usize>(), prop::collection::vec(any::<u8>(), 1..16))
            .prop_map(|(pos, bytes)| Mutation::InsertBytes { pos, bytes }),
        (any::<usize>(), interesting_u32())
            .prop_map(|(pos, val)| Mutation::OverwriteU32Be { pos, val }),
        (any::<usize>(), interesting_u32())
            .prop_map(|(pos, val)| Mutation::OverwriteU32Le { pos, val }),
    ]
}

fn apply_mutations(seed: &[u8], mutations: &[Mutation]) -> Vec<u8> {
    let mut buf = seed.to_vec();
    for m in mutations {
        match m {
            Mutation::FlipByte { pos, mask } => {
                if !buf.is_empty() {
                    let idx = pos % buf.len();
                    buf[idx] ^= mask;
                }
            }
            Mutation::SetByte { pos, val } => {
                if !buf.is_empty() {
                    let idx = pos % buf.len();
                    buf[idx] = *val;
                }
            }
            Mutation::Truncate { len } => {
                if !buf.is_empty() {
                    let new_len = len % (buf.len() + 1);
                    buf.truncate(new_len);
                }
            }
            Mutation::DeleteRange { pos, count } => {
                if !buf.is_empty() {
                    let start = pos % buf.len();
                    let end = start.saturating_add(*count).min(buf.len());
                    buf.drain(start..end);
                }
            }
            Mutation::InsertBytes { pos, bytes } => {
                let idx = if buf.is_empty() {
                    0
                } else {
                    pos % (buf.len() + 1)
                };
                if buf.len() + bytes.len() <= 65_536 {
                    buf.splice(idx..idx, bytes.iter().copied());
                }
            }
            Mutation::OverwriteU32Be { pos, val } => {
                if buf.len() >= 4 {
                    let idx = pos % (buf.len() - 3);
                    buf[idx..idx + 4].copy_from_slice(&val.to_be_bytes());
                }
            }
            Mutation::OverwriteU32Le { pos, val } => {
                if buf.len() >= 4 {
                    let idx = pos % (buf.len() - 3);
                    buf[idx..idx + 4].copy_from_slice(&val.to_le_bytes());
                }
            }
        }
    }
    buf
}

fn zip_entry_crcs(zip: &[u8]) -> Vec<(String, u32, u32)> {
    let eocd = zip
        .windows(4)
        .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
        .unwrap();
    let count = u16::from_le_bytes([zip[eocd + 10], zip[eocd + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        zip[eocd + 16],
        zip[eocd + 17],
        zip[eocd + 18],
        zip[eocd + 19],
    ]) as usize;
    let mut pos = cd_offset;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        assert_eq!(&zip[pos..pos + 4], &[0x50, 0x4B, 0x01, 0x02]);
        let central_crc =
            u32::from_le_bytes([zip[pos + 16], zip[pos + 17], zip[pos + 18], zip[pos + 19]]);
        let name_len = u16::from_le_bytes([zip[pos + 28], zip[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([zip[pos + 30], zip[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([zip[pos + 32], zip[pos + 33]]) as usize;
        let lfh_offset =
            u32::from_le_bytes([zip[pos + 42], zip[pos + 43], zip[pos + 44], zip[pos + 45]])
                as usize;
        let name = std::str::from_utf8(&zip[pos + 46..pos + 46 + name_len])
            .unwrap()
            .to_owned();
        assert_eq!(&zip[lfh_offset..lfh_offset + 4], &[0x50, 0x4B, 0x03, 0x04]);
        let local_crc = u32::from_le_bytes([
            zip[lfh_offset + 14],
            zip[lfh_offset + 15],
            zip[lfh_offset + 16],
            zip[lfh_offset + 17],
        ]);
        out.push((name, local_crc, central_crc));
        pos += 46 + name_len + extra_len + comment_len;
    }
    out
}

fn build_minimal_cdf(sample: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"CDF\x01");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&10u32.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(b"point_number");
    out.extend_from_slice(&4u32.to_be_bytes());
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&11u32.to_be_bytes());
    out.extend_from_slice(b"sample_name\0");
    out.extend_from_slice(&2u32.to_be_bytes());
    let sbytes = sample.as_bytes();
    out.extend_from_slice(&(sbytes.len() as u32).to_be_bytes());
    out.extend_from_slice(sbytes);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    out.extend_from_slice(&11u32.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&15u32.to_be_bytes());
    out.extend_from_slice(b"ordinate_values\0");
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&5u32.to_be_bytes());
    out.extend_from_slice(&16u32.to_be_bytes());
    let data_offset = (out.len() + 4) as u32;
    out.extend_from_slice(&data_offset.to_be_bytes());
    for v in [1.0f32, 2.5, 1.5, 0.25] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out
}

fn build_minimal_ch() -> Vec<u8> {
    let mut buf = vec![0u8; 0x1800];
    buf[0] = 3;
    buf[1..4].copy_from_slice(b"130");
    buf[0x11A..0x11E].copy_from_slice(&0i32.to_be_bytes());
    buf[0x11E..0x122].copy_from_slice(&60_000i32.to_be_bytes());
    buf[0x127C..0x1284].copy_from_slice(&0.5_f64.to_be_bytes());
    buf.push(0x10);
    buf.push(3);
    for d in [10i16, 20, -5] {
        buf.extend_from_slice(&d.to_be_bytes());
    }
    buf
}

fn build_minimal_ch179(sample: &str, operator: &str) -> Vec<u8> {
    let mut buf = vec![0u8; 0x1800];
    buf[0] = 3;
    buf[1..4].copy_from_slice(b"179");
    let write_u16_pascal = |dst: &mut [u8], off: usize, s: &str| {
        let units: Vec<u16> = s.encode_utf16().collect();
        dst[off] = units.len().min(200) as u8;
        for (i, u) in units.iter().take(200).enumerate() {
            dst[off + 1 + i * 2..off + 3 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
    };
    write_u16_pascal(&mut buf, 0x35A, sample);
    write_u16_pascal(&mut buf, 0x559, "sample desc");
    write_u16_pascal(&mut buf, 0x758, operator);
    write_u16_pascal(&mut buf, 0xA0E, "METHOD.M");
    write_u16_pascal(&mut buf, 0xC11, "HPLC-1");
    buf
}

fn build_minimal_chromeleon() -> Vec<u8> {
    let name = b"UV_VIS_1";
    let mut hdr_body = vec![0u8; 15 + name.len()];
    hdr_body[14] = name.len() as u8;
    hdr_body[15..].copy_from_slice(name);
    let mut out = Vec::new();
    out.extend_from_slice(b"SignHdr\0");
    out.extend_from_slice(&((16 + hdr_body.len()) as u64).to_le_bytes());
    out.extend_from_slice(&hdr_body);
    let mut pts_body = Vec::new();
    pts_body.extend_from_slice(&1.0f64.to_le_bytes());
    pts_body.extend_from_slice(&1.0f64.to_le_bytes());
    pts_body.extend_from_slice(&[1, 10, 1, 20, 0x40]);
    out.extend_from_slice(b"PtsLL2Df");
    out.extend_from_slice(&((16 + pts_body.len()) as u64).to_le_bytes());
    out.extend_from_slice(&pts_body);
    out
}

fn build_minimal_omnic(title: &str) -> Vec<u8> {
    let hdr_off = 560usize;
    let hdr_len = 140usize;
    let pts_off = hdr_off + hdr_len;
    let pts_len = 16usize;
    let mut buf = vec![0u8; pts_off + pts_len];
    buf[..20].copy_from_slice(b"Spectral Data File\r\n");
    let tbytes = title.as_bytes();
    buf[30..30 + tbytes.len().min(254)].copy_from_slice(&tbytes[..tbytes.len().min(254)]);
    buf[286..292].copy_from_slice(b"\x1a\x00\x01\x00\xca\x03");
    buf[292..294].copy_from_slice(&1u16.to_le_bytes());
    buf[294..296].copy_from_slice(&2u16.to_le_bytes());
    buf[296..300].copy_from_slice(&3_950_000_000u32.to_le_bytes());
    buf[304] = 2;
    buf[306..310].copy_from_slice(&(hdr_off as u32).to_le_bytes());
    buf[310..314].copy_from_slice(&(hdr_len as u32).to_le_bytes());
    buf[320] = 3;
    buf[322..326].copy_from_slice(&(pts_off as u32).to_le_bytes());
    buf[326..330].copy_from_slice(&(pts_len as u32).to_le_bytes());
    buf[hdr_off + 4..hdr_off + 8].copy_from_slice(&4i32.to_le_bytes());
    buf[hdr_off + 12] = 17;
    buf[hdr_off + 16..hdr_off + 20].copy_from_slice(&4000.0f32.to_le_bytes());
    buf[hdr_off + 20..hdr_off + 24].copy_from_slice(&400.0f32.to_le_bytes());
    for (i, v) in [0.1f32, 0.5, 0.9, 0.2].iter().enumerate() {
        buf[pts_off + i * 4..pts_off + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    buf
}

fn build_mnova_doc(owner: &str, comment: &str, solvent: &str, version: u32) -> Vec<u8> {
    let table = [
        mnova_row(
            "Data File Name",
            &format!("//nmr-pc/{owner}/20250905/1/fid"),
            "",
            "",
            1007,
            version,
        ),
        mnova_row(
            "Comment",
            comment,
            "",
            "=Str.trimStr(title())",
            1001,
            version,
        ),
        mnova_row("Owner", owner, "OWNER", "", 1001, version),
        mnova_row("Solvent", solvent, "$SOLVENT", "", 1001, version),
    ]
    .concat();
    let acqus = format!(
        "##TITLE= Parameter file, TopSpin 4.5.0\n##$NUC1= <1H>\n##OWNER= {owner}\n\
         $$ D:/nmr_data/{owner}/20250905/1/acqus\n"
    );
    let points: Vec<u8> = [1.5f32, -2.0, 3.25, 0.5]
        .iter()
        .flat_map(|p| p.to_be_bytes())
        .collect();
    let fid_header = b"\0\0\0\0\x01\0\0\x04\0\x05\0\x04\0\0\x01";
    let fid = [
        &be32(&[(fid_header.len() + points.len()) as u32])[..],
        fid_header,
        &points,
    ]
    .concat();
    [
        &b"Mestrelab Research S.L.\xf1\xe2\xd3\xc4"[..],
        &[0; 64],
        &table,
        &be32(&[1]),
        &mnova_file_entry(
            "acqus",
            acqus.as_bytes(),
            &format!("//nmr-pc/{owner}/1/acqus"),
        ),
        &[0; 16],
        &fid,
    ]
    .concat()
}

fn build_minimal_thermo_run(login: &str, sample: &str) -> Vec<u8> {
    let utf16_field = |text: &str| -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut out = Vec::with_capacity(4 + units.len() * 2);
        out.extend_from_slice(&(units.len() as u32).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    };
    let mut buf = vec![0u8; 1356];
    buf[..thermo::MAGIC.len()].copy_from_slice(thermo::MAGIC);
    buf[0x22..0x24].copy_from_slice(&thermo::FILE_TYPE_RAW.to_le_bytes());
    buf[0x24..0x28].copy_from_slice(&66u32.to_le_bytes());
    let login_bytes: Vec<u8> = login
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .take(50)
        .collect();
    buf[0x30..0x30 + login_bytes.len()].copy_from_slice(&login_bytes);
    buf.extend_from_slice(&[0u8; 64]);
    for i in 0..31 {
        if i == 16 {
            buf.extend_from_slice(&0u32.to_le_bytes());
        }
        let text = if i == 1 { sample } else { "" };
        buf.extend_from_slice(&utf16_field(text));
    }
    buf.extend_from_slice(&[0u8; 24]);
    buf.extend_from_slice(&0u32.to_le_bytes());
    let rfi_start = buf.len();
    buf.extend_from_slice(&[0u8; 0x740]);
    for _ in 0..6 {
        buf.extend_from_slice(&utf16_field(""));
    }
    let data_addr = buf.len() as u64;
    buf[rfi_start + 0x328..rfi_start + 0x330].copy_from_slice(&data_addr.to_le_bytes());
    buf
}

fn build_minimal_masshunter_profile_segment() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&10_000f64.to_le_bytes());
    out.extend_from_slice(&1.0f64.to_le_bytes());
    out.extend_from_slice(&(32u32 | (0x90u32 << 24)).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&(-11i32).to_le_bytes());
    out.extend_from_slice(&42i32.to_le_bytes());
    out
}

fn build_minimal_bruker_pdata() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let acqus =
        b"##TITLE= Synthetic\n##$NUC1= <1H>\n##$SFO1= 400.13\n##$SW= 16.0\n##$NS= 16\n".to_vec();
    let procs = b"##$SI= 8\n##$SF= 400.13\n##$SW_p= 6402.08\n##$OFFSET= 12.0\n##$BYTORDP= 0\n##$DTYPP= 0\n##$NC_proc= 0\n".to_vec();
    let mut data_1r = Vec::with_capacity(32);
    for v in [0i32, 10, 50, 200, 50, 10, 0, -5] {
        data_1r.extend_from_slice(&v.to_le_bytes());
    }
    (acqus, procs, data_1r)
}

fn build_minimal_waters_idx_dat() -> (Vec<u8>, Vec<u8>) {
    let mut dat = Vec::new();
    for pair in [(100u16, 200u16), (300, 400)] {
        dat.extend_from_slice(&pair.0.to_le_bytes());
        dat.extend_from_slice(&pair.1.to_le_bytes());
    }
    let mut idx = vec![0u8; 22];
    idx[0..4].copy_from_slice(&0u32.to_le_bytes());
    idx[4..8].copy_from_slice(&2u32.to_le_bytes());
    idx[12..16].copy_from_slice(&0.5f32.to_le_bytes());
    idx[16..20].copy_from_slice(&600.0f32.to_le_bytes());
    (idx, dat)
}

fn build_acaml(sample: &str, login: &str) -> Vec<u8> {
    format!(
        "<ACAML xmlns=\"urn:schemas-agilent-com:acaml21\"><Doc><DocInfo>\
         <CreatedByUser>{login}</CreatedByUser>\
         <CustomField Name=\"InjectionMetaDataItems\"><Xml>\
         <ArrayOfInjectionMetaData xmlns=\"\">\
         <InjectionMetaData AcqMethodName=\"GC_STD\" DaMethodName=\"AREA\" \
         InjectionAcqDateTime=\"2026-01-01T00:00:00Z\" InjectionId=\"i1\" \
         InstrumentName=\"Agilent 8890\" InjectionVolume=\"1.0\" \
         RawDataFileName=\"run1.dx\" SampleName=\"{sample}\" \
         SampleType=\"Sample\" VialNumber=\"1\" />\
         </ArrayOfInjectionMetaData></Xml></CustomField></DocInfo>\
         <Content><Injections>\
         <MeasData id=\"i1\"><Info><CreatedBy><Username>{login}</Username></CreatedBy></Info>\
         <AcquitionStatus><Status>Complete</Status></AcquitionStatus>\
         <ExternalResultPath>run1.rx</ExternalResultPath></MeasData>\
         </Injections></Content></Doc></ACAML>"
    )
    .into_bytes()
}

fn build_minimal_uvtext() -> &'static [u8] {
    b"Index\tWavelength (nm)\tAbs\n1\t200.0\t0.12\n2\t250.0\t0.45\n"
}

fn build_minimal_newstyle_data() -> &'static [u8] {
    b"<Data unit=\"mAu\" count=\"4\">0.10 0.50 4.25 1.10</Data>"
}

#[test]
fn seeds_parse() {
    let ole_seed = build_compound_file(&[
        ("File Property", b"SampleName\0test\0"),
        ("LSS Data/PDA Data/Ch1", &[0u8; 64]),
    ]);
    OleFile::parse(&ole_seed).unwrap();

    let cdf_seed = build_minimal_cdf("SAMP01");
    NetCdfFile::parse(&cdf_seed).unwrap();
    andi::read_cdf(&cdf_seed).unwrap();

    chemstation::read_ch(&build_minimal_ch()).unwrap();
    written::read(
        "openlab",
        "DAD1.ch",
        &build_minimal_ch179("SAMP01", "alice"),
    )
    .unwrap();
    chromeleon::read_signal(&build_minimal_chromeleon()).unwrap();
    omnic::read_spa(&build_minimal_omnic("Sample IR Spectrum")).unwrap();

    let acaml_seed = build_acaml("SAMP01", "alice");
    openlab::read_acaml(&acaml_seed).unwrap();
    let zip_seed = build_zip(&[
        ("sequence.acaml", &acaml_seed, true),
        ("DAD1.ch", &build_minimal_ch179("SAMP01", "alice"), false),
    ]);
    ZipArchive::parse(&zip_seed).unwrap();

    let mnova_seed = build_mnova_doc("zhangsan", "sample note", "DMSO", 14);
    assert!(!mnova::parse_embedded(&mnova_seed).unwrap().is_empty());
    assert!(!mnova::parse_rows(&mnova_seed).unwrap().is_empty());

    let thermo_seed = build_minimal_thermo_run("LAB\\alice", "SAMP01");
    thermo::parse_run(&thermo_seed).unwrap();
    thermo::parse_raw_document(&thermo_seed).unwrap();

    let mh_seg = build_minimal_masshunter_profile_segment();
    let cal = [0.001, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    masshunter::decode_profile_spectrum(&mh_seg, 32, &cal, None).unwrap();

    let (acqus_seed, procs_seed, data_1r_seed) = build_minimal_bruker_pdata();
    bruker::read_pdata(Some(&acqus_seed), &procs_seed, &data_1r_seed).unwrap();

    let (w_idx, w_dat) = build_minimal_waters_idx_dat();
    let w_hdr = b"$$ Sample Description: test\n$$ Instrument: SQD2\n";
    waters::read_bundle(&[
        ("_HEADER.TXT", w_hdr.as_slice()),
        ("_FUNC001.IDX", w_idx.as_slice()),
        ("_FUNC001.DAT", w_dat.as_slice()),
    ])
    .unwrap();

    uvtext::read_uvtext(build_minimal_uvtext()).unwrap();
    newstyle::read_data(build_minimal_newstyle_data()).unwrap();
}

proptest! {
    #![proptest_config(fast_config(64))]

    #[test]
    fn arbitrary_bytes_never_panic_detect_and_containers(
        data in prop::collection::vec(any::<u8>(), 0..2048),
        ext in prop_oneof![
            Just(""),
            Just("a.lcd"),
            Just("a.lcm"),
            Just("a.cdf"),
            Just("a.acaml"),
            Just("a.rx"),
            Just("a.dx"),
            Just("a.ch"),
            Just("a.ms"),
            Just("a.raw"),
            Just("a.sld"),
            Just("a.spa"),
            Just("a.mnova"),
            Just("a.Data"),
            Just("a.icm"),
            Just("a.txt"),
            Just("acqus"),
            Just("procs"),
            Just("_HEADER.TXT"),
        ]
    ) {
        let name = if ext.is_empty() { None } else { Some(ext) };
        let _ = detect::detect(name, &data);
        let _ = detect::read(name, &data);
        let _ = detect::read_files(&[(ext, &data)]);

        if let Ok(ole) = OleFile::parse(&data) {
            let _ = ole.unallocated();
            for info in ole.streams().iter().take(16) {
                let _ = ole.exists(&info.name);
                let _ = ole.stream_size(&info.name);
                let _ = ole.extents(&info.name);
                let _ = ole.stream(&info.name);
            }
            let _ = shimadzu::classify(&ole);
            let _ = shimadzu::read_lcd_ole(&ole);
            let _ = shimadzu::read_lcm_ole(&ole);
            let _ = shimadzu::chromatograms_ole(&ole);
        }

        if let Ok(zip) = ZipArchive::parse(&data) {
            for info in zip.entry_infos().iter().take(16) {
                let _ = zip.read_by_name(&info.name);
                let _ = zip.read_by_name_ignore_ascii_case(&info.name);
            }
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_shimadzu_and_ole_place(
        data in prop::collection::vec(any::<u8>(), 0..1024),
        start in 0usize..2048,
        end in 0usize..2048,
    ) {
        let _ = shimadzu::read_lcd(&data);
        let _ = shimadzu::read_lcm(&data);
        let _ = shimadzu::read_run(&data);
        let _ = shimadzu::chromatograms(&data);
        let _ = shimadzu::parse_properties(&data);
        let _ = shimadzu::parse_peak_table(&data);
        let _ = shimadzu::decode_deltas(&data);
        let _ = shimadzu::parse_trace(&data);

        let text = String::from_utf8_lossy(&data);
        let _ = shimadzu::parse_filetime(Some(&text), Some(&text));
        let _ = shimadzu::parse_inj_vol(&text);

        let extents = [(0, 64), (128, 256), (512, 600)];
        let _ = ole::place(&extents, start, end);
    }

    #[test]
    fn arbitrary_bytes_never_panic_netcdf_and_andi(
        data in prop::collection::vec(any::<u8>(), 0..2048),
    ) {
        if let Ok(nc) = NetCdfFile::parse(&data) {
            let _ = nc.dimensions();
            let _ = nc.global_attrs();
            for var in nc.variables().iter().take(16) {
                let _ = nc.read_var_f64(&var.name);
                let _ = nc.read_var_scalar_f64(&var.name);
                let _ = nc.read_var_string(&var.name);
                let _ = nc.read_var_strings(&var.name);
            }
        }
        let _ = andi::parse_cdf(&data);
        let _ = andi::read_cdf(&data);
    }

    #[test]
    fn arbitrary_bytes_never_panic_bruker(
        data in prop::collection::vec(any::<u8>(), 0..1024),
        points in prop::collection::vec((any::<f64>(), any::<f64>()), 0..64),
        lo in any::<f64>(),
        hi in any::<f64>(),
        flank in any::<f64>(),
        bins in 0usize..128,
    ) {
        let text = String::from_utf8_lossy(&data);
        let _ = bruker::parse_jcamp(&text);
        let _ = bruker::parse_acqus_fields(&text);
        let acqus = bruker::parse_acqus(&text).ok();
        let _ = bruker::parse_acqus_bytes(&data);
        let procs = bruker::parse_procs(&text).ok();
        let _ = bruker::parse_procs_bytes(&data);
        let _ = bruker::read_acqus(&data);
        let _ = bruker::read_pdata(Some(&data), &data, &data);
        if let Some(ref p) = procs {
            let _ = bruker::read_1r(&data, p, acqus.as_ref());
        }
        let _ = bruker::integral(&points, lo, hi, flank);
        let _ = bruker::multiplet_center(&points, lo, hi, flank);
        let _ = minmax_bins(&points, bins);
    }

    #[test]
    fn arbitrary_bytes_never_panic_chemstation_and_chromeleon(
        data in prop::collection::vec(any::<u8>(), 0..1024),
    ) {
        let _ = chemstation::is_chemstation_ch(&data);
        let _ = chemstation::is_chemstation_ms(&data);
        let _ = chemstation::read_ch(&data);
        let _ = chemstation::read_ms(&data);
        let _ = chemstation::read_bundle(&[("DAD1A.ch", &data), ("data.ms", &data)]);

        let _ = chromeleon::signal_name(&data);
        let _ = chromeleon::decode_signal(&data);
        let _ = chromeleon::read_signal(&data);
        let _ = chromeleon::read_bundle(&[("UV.raw", &data), ("header.xml", &data)]);
        let _ = chromeleon::read_header(&data);
        let _ = chromeleon::logins(&data);
        let text = String::from_utf8_lossy(&data);
        let _ = chromeleon::made_at(&text);
    }

    #[test]
    fn arbitrary_bytes_never_panic_masshunter(
        bin in prop::collection::vec(any::<u8>(), 0..1024),
        xsd in prop::collection::vec(any::<u8>(), 0..512),
        num_points in 0u32..4096,
        bin_width in 1e-3f64..10.0,
        max_mz in 0f64..5000.0,
    ) {
        let _ = masshunter::read_bundle(&[
            ("AcqData/MSScan.bin", &bin),
            ("AcqData/MSScan.xsd", &xsd),
            ("AcqData/MSProfile.bin", &bin),
            ("AcqData/sample_info.xml", &xsd),
        ]);
        let _ = masshunter::parse_profile_scans(&bin, &xsd, Some(&xsd), Some(&bin), Some(&xsd));
        let _ = masshunter::peak_spans(&bin, &xsd, Some(&xsd));
        let _ = masshunter::parse_cd(&bin);
        let _ = masshunter::parse_stg(&bin);
        let cal = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let _ = masshunter::decode_profile_spectrum(&bin, num_points, &cal, None);
        let _ = masshunter::read_run(
            Some(&xsd),
            Some(&xsd),
            Some(&xsd),
            Some(&xsd),
            Some(&xsd),
        );
        let _ = masshunter::read_worklist(&xsd);

        let scan = MassHunterScan {
            minutes: 0.5,
            polarity: "+".to_owned(),
            tic: 100.0,
            offset: 0,
            length: bin.len() as u64,
            points: num_points,
            calibration: cal,
            flags: None,
        };
        if let Ok(mut binner) = MassHunterBinner::new(vec![scan], 16, bin_width, max_mz, 1024) {
            if binner.wanted().is_some() {
                let _ = binner.feed(&bin);
            }
            let _ = binner.finish();
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_mnova(
        data in prop::collection::vec(any::<u8>(), 0..1024),
    ) {
        let _ = mnova::zlib_streams(&data);
        let _ = mnova::parse_embedded(&data);
        let _ = mnova::parse_rows(&data);
        let placed = mnova::parse_measurements(&data);
        let axes = mnova::parse_axes(&data);
        for axis in axes.iter().take(4) {
            let _ = axis.ppm(16);
        }
        let _ = mnova::parse_spectra(&data);
        let _ = mnova::parse_j2k_frames(&data);
        let _ = mnova::document(&data);
        let _ = mnova::unplaced(&data, &placed);
    }

    #[test]
    fn arbitrary_bytes_never_panic_thermo_openlab_omnic_newstyle_uv_waters(
        data in prop::collection::vec(any::<u8>(), 0..1024),
        other in prop::collection::vec(any::<u8>(), 0..256),
        header_offset in any::<u64>(),
        bin_width in any::<f64>(),
    ) {
        let _ = thermo::parse_run(&data);
        let _ = thermo::parse_sequence(&data);
        let _ = thermo::parse_document(&data);
        let _ = thermo::parse_raw_document(&data);
        let _ = thermo::parse_sld_document(&data);
        let _ = thermo::ms_header_ranges(header_offset);
        let _ = thermo::ms_header_offset(&data);
        let _ = thermo::decode_scan_range(&data, &other);
        let _ = thermo::decode_scan_index(&data, header_offset);
        let _ = thermo::decode_peak_record(&data);
        let _ = thermo::decode_peak_pairs(&data);
        let _ = thermo::read_raw(&data);

        let _ = openlab::parse_acaml(&data);
        let _ = openlab::read_acaml(&data);
        let _ = openlab::inspect_rx(&data);
        let _ = openlab::parse_rx_peaks(&data);
        let _ = openlab::read_rx(&data);
        let _ = openlab::inspect_dx(&data);
        let _ = openlab::read_dx(&data);
        let _ = openlab::read_bundle(&[
            ("sequence.acaml", &data),
            ("run1.rx", &data),
            ("run1.dx", &data),
        ]);
        let text = String::from_utf8_lossy(&data);
        let _ = openlab::names_a_person(&text);
        let _ = openlab::written_values("sequence.acaml", &data);

        let _ = omnic::parse_header(&data);
        let _ = omnic::parse_spa(&data);
        let _ = omnic::read_spa(&data);
        if let Ok(doc) = omnic::parse_document(&data) {
            let _ = omnic::select_fields_to_mask(&data, &doc);
        }

        if let Ok(doc) = uvspe::parse_document(&data) {
            let _ = uvspe::select_fields_to_mask(&data, &doc);
        }

        let _ = newstyle::read_data(&data);
        let _ = newstyle::read_icm(&data);
        let _ = newstyle::read_bundle(&[("run.Data", &data), ("m.icm", &other)]);

        let _ = uvtext::parse_uvtext(&data);
        let _ = uvtext::read_uvtext(&data);
        for kind in [
            uvtext::UvTextKind::All,
            uvtext::UvTextKind::Sca,
            uvtext::UvTextKind::Xls,
            uvtext::UvTextKind::Txt,
        ] {
            if let Ok(doc) = uvtext::parse_document(kind, &data) {
                let _ = uvtext::select_fields_to_mask(&data, &doc);
            }
            let _ = uvtext::kept_text_fields(kind, &data);
        }

        let _ = waters::pair_has_complete_scan(&data, other.len());
        let _ = waters::read_header(&data);
        let waters_files = [
            ("_HEADER.TXT", data.as_slice()),
            ("_extern.inf", other.as_slice()),
            ("_FUNC001.IDX", data.as_slice()),
            ("_FUNC001.DAT", other.as_slice()),
        ];
        let _ = waters::parse_acquisition(&waters_files);
        let _ = waters::read_bundle(&waters_files);
        let _ = waters::read_polarities(&waters_files, bin_width);
        let _ = waters::is_bundle_ready(&[
            WatersBundleFile {
                relative_path: "_HEADER.TXT",
                size_bytes: data.len() as u64,
                idx_bytes: Some(&data),
            },
            WatersBundleFile {
                relative_path: "_FUNC001.IDX",
                size_bytes: data.len() as u64,
                idx_bytes: Some(&data),
            },
            WatersBundleFile {
                relative_path: "_FUNC001.DAT",
                size_bytes: other.len() as u64,
                idx_bytes: Some(&other),
            },
        ]);
    }

    #[test]
    fn arbitrary_bytes_never_panic_written_all_formats(
        data in prop::collection::vec(any::<u8>(), 0..1024),
    ) {
        let cases: &[(&str, &str)] = &[
            ("andi", "run.cdf"),
            ("shimadzu", "run.lcd"),
            ("bruker", "acqus"),
            ("bruker", "title"),
            ("bruker", "audit.xml"),
            ("bruker", "info.txt"),
            ("waters", "_HEADER.TXT"),
            ("waters", "_extern.inf"),
            ("waters", "_inlet.inf"),
            ("waters", "_HISTORY.INF"),
            ("masshunter", "AcqData/sample_info.xml"),
            ("masshunter", "AcqData/qualresult.bin"),
            ("chromeleon", "run.cmd"),
            ("chromeleon", "header.xml"),
            ("chromeleon", "UV.raw"),
            ("thermo", "run.raw"),
            ("thermo", "seq.sld"),
            ("omnic", "ir.spa"),
            ("uv", "scan.all"),
            ("uv", "scan.sca"),
            ("uv", "scan.txt"),
            ("uv", "scan.xls"),
            ("uv", "scan.spe"),
            ("openlab", "sequence.acaml"),
            ("openlab", "run.ch"),
            ("openlab", "run.dx!10/audittrail"),
            ("mnova", "doc.mnova"),
        ];
        for &(format, path) in cases {
            if let Ok(values) = written::read(format, path, &data) {
                for v in &values {
                    if let Some(at) = v.at {
                        prop_assert!(at + v.value.len() <= data.len());
                        prop_assert_eq!(&data[at..at + v.value.len()], v.value);
                    }
                }
            }
            let _ = written::compressed(path, &data);
            let _ = written::encodings(path, &data);
            let _ = written::place(path);
        }
        let _ = written::mnova_document::read(&data);
        let _ = written::format_of(&[("doc.mnova", Some(&data)), ("run.dx", Some(&data))]);
        let _ = written::unpack(&[("doc.mnova", &data), ("run.dx", &data)]);
        let _ = written::pack(&[("doc.mnova", &data), ("run.dx", &data), ("seq.mfx", &data)]);
        let mut stream = vec![0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0];
        stream.extend(&data);
        for d in [&data, &stream] {
            if let Ok(parsed) = masshunter::parse_qual_result(d) {
                prop_assert_eq!(parsed.len, d.len());
                prop_assert!(parsed.spans.iter().all(|s| s.start <= s.end && s.end <= d.len()));
                prop_assert!(parsed.mask_spans.iter().all(|s| s.start <= s.end && s.end <= d.len()));
                prop_assert!(parsed.text_spans.iter().all(|&(a, b, _)| a <= b && b <= d.len()));
            }
        }
        if let Ok(found) = written::spe::read(&data) {
            prop_assert!(found.operators.iter().chain(&found.samples).all(|r| r.end <= data.len()));
            prop_assert!(written::spe::measured(&data).is_ok());
        }
    }

    #[test]
    fn a_uv_spe_measure_ignores_only_its_operators_and_sample_names(
        records in prop::collection::vec(prop::collection::vec(any::<u8>(), 525), 0..4),
        header in prop::collection::vec(any::<u8>(), 1050),
        flip in any::<prop::sample::Index>(),
    ) {
        let data = [header, records.concat()].concat();
        let Ok(found) = written::spe::read(&data) else { return Ok(()); };
        let typed: Vec<_> = found.operators.iter().chain(&found.samples).cloned().collect();
        let mut masked = data.clone();
        for r in &typed {
            masked[r.clone()].fill(b'X');
        }
        prop_assert_eq!(written::spe::measured(&masked).unwrap(), written::spe::measured(&data).unwrap());
        let i = flip.index(data.len());
        if !typed.iter().any(|r| r.contains(&i)) {
            let mut moved = data.clone();
            moved[i] ^= 1;
            if let Ok(m) = written::spe::measured(&moved) {
                prop_assert_ne!(m, written::spe::measured(&data).unwrap());
            }
        }
    }

    #[test]
    fn mutated_valid_fixtures_never_panic(
        mutations in prop::collection::vec(mutation_strategy(), 1..6),
    ) {
        let ole_seed = build_compound_file(&[
            ("File Property", b"SampleName\0test\0"),
            ("LSS Data/PDA Data/Ch1", &[0u8; 64]),
        ]);
        let mutated_ole = apply_mutations(&ole_seed, &mutations);
        let _ = OleFile::parse(&mutated_ole);
        let _ = shimadzu::read_lcd(&mutated_ole);
        let _ = shimadzu::read_lcm(&mutated_ole);
        let _ = shimadzu::read_run(&mutated_ole);
        let _ = written::read("shimadzu", "run.lcd", &mutated_ole);

        let cdf_seed = build_minimal_cdf("SAMP01");
        let mutated_cdf = apply_mutations(&cdf_seed, &mutations);
        let _ = NetCdfFile::parse(&mutated_cdf);
        let _ = andi::parse_cdf(&mutated_cdf);
        let _ = andi::read_cdf(&mutated_cdf);
        let _ = written::read("andi", "run.cdf", &mutated_cdf);

        let ch_seed = build_minimal_ch();
        let mutated_ch = apply_mutations(&ch_seed, &mutations);
        let _ = chemstation::read_ch(&mutated_ch);

        let ch179_seed = build_minimal_ch179("SAMP01", "alice");
        let mutated_ch179 = apply_mutations(&ch179_seed, &mutations);
        let _ = written::read("openlab", "DAD1.ch", &mutated_ch179);

        let chr_seed = build_minimal_chromeleon();
        let mutated_chr = apply_mutations(&chr_seed, &mutations);
        let _ = chromeleon::decode_signal(&mutated_chr);
        let _ = chromeleon::read_signal(&mutated_chr);

        let spa_seed = build_minimal_omnic("Sample IR Spectrum");
        let mutated_spa = apply_mutations(&spa_seed, &mutations);
        let _ = omnic::parse_spa(&mutated_spa);
        let _ = omnic::read_spa(&mutated_spa);
        if let Ok(doc) = omnic::parse_document(&mutated_spa) {
            let _ = omnic::select_fields_to_mask(&mutated_spa, &doc);
        }
        let _ = written::read("omnic", "ir.spa", &mutated_spa);

        let acaml_seed = build_acaml("SAMP01", "alice");
        let mutated_acaml = apply_mutations(&acaml_seed, &mutations);
        let _ = openlab::parse_acaml(&mutated_acaml);
        let _ = openlab::read_acaml(&mutated_acaml);
        let _ = openlab::written_values("sequence.acaml", &mutated_acaml);

        let zip_seed = build_zip(&[
            ("sequence.acaml", &acaml_seed, true),
            ("DAD1.ch", &ch179_seed, false),
        ]);
        let mutated_zip = apply_mutations(&zip_seed, &mutations);
        let _ = ZipArchive::parse(&mutated_zip);
        let _ = openlab::inspect_dx(&mutated_zip);
        let _ = openlab::read_dx(&mutated_zip);
        let _ = openlab::inspect_rx(&mutated_zip);
        let _ = openlab::read_rx(&mutated_zip);
        let _ = written::unpack(&[("run.dx", &mutated_zip)]);
        let _ = written::pack(&[("run.dx", &mutated_zip)]);

        let mnova_seed = build_mnova_doc("zhangsan", "sample note", "DMSO", 14);
        let mutated_mnova = apply_mutations(&mnova_seed, &mutations);
        let _ = mnova::parse_embedded(&mutated_mnova);
        let _ = mnova::parse_rows(&mutated_mnova);
        let _ = mnova::parse_measurements(&mutated_mnova);
        let _ = mnova::parse_axes(&mutated_mnova);
        let _ = mnova::parse_spectra(&mutated_mnova);
        let _ = mnova::document(&mutated_mnova);
        let _ = written::read("mnova", "doc.mnova", &mutated_mnova);
        let _ = written::compressed("doc.mnova", &mutated_mnova);
        let _ = written::unpack(&[("doc.mnova", &mutated_mnova)]);
        let _ = written::pack(&[("doc.mnova", &mutated_mnova)]);

        let thermo_seed = build_minimal_thermo_run("LAB\\alice", "SAMP01");
        let mutated_thermo = apply_mutations(&thermo_seed, &mutations);
        let _ = thermo::parse_run(&mutated_thermo);
        let _ = thermo::parse_sequence(&mutated_thermo);
        let _ = thermo::parse_document(&mutated_thermo);
        let _ = thermo::read_raw(&mutated_thermo);
        let _ = written::read("thermo", "run.raw", &mutated_thermo);

        let mh_seg = build_minimal_masshunter_profile_segment();
        let mutated_mh = apply_mutations(&mh_seg, &mutations);
        let cal = [0.001, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let _ = masshunter::decode_profile_spectrum(&mutated_mh, 32, &cal, None);

        let (acqus_seed, procs_seed, data_1r_seed) = build_minimal_bruker_pdata();
        let mutated_procs = apply_mutations(&procs_seed, &mutations);
        let mutated_1r = apply_mutations(&data_1r_seed, &mutations);
        let _ = bruker::read_pdata(Some(&acqus_seed), &mutated_procs, &mutated_1r);
        let _ = bruker::read_acqus(&apply_mutations(&acqus_seed, &mutations));

        let (w_idx, w_dat) = build_minimal_waters_idx_dat();
        let m_idx = apply_mutations(&w_idx, &mutations);
        let m_dat = apply_mutations(&w_dat, &mutations);
        let w_hdr = b"$$ Sample Description: test\n$$ Instrument: SQD2\n";
        let _ = waters::pair_has_complete_scan(&m_idx, m_dat.len());
        let _ = waters::read_bundle(&[
            ("_HEADER.TXT", w_hdr.as_slice()),
            ("_FUNC001.IDX", m_idx.as_slice()),
            ("_FUNC001.DAT", m_dat.as_slice()),
        ]);
        let _ = waters::read_polarities(
            &[
                ("_HEADER.TXT", w_hdr.as_slice()),
                ("_FUNC001.IDX", m_idx.as_slice()),
                ("_FUNC001.DAT", m_dat.as_slice()),
            ],
            0.5,
        );

        let mutated_uv = apply_mutations(build_minimal_uvtext(), &mutations);
        let _ = uvtext::parse_uvtext(&mutated_uv);
        let _ = uvtext::read_uvtext(&mutated_uv);
        if let Ok(doc) = uvtext::parse_document(uvtext::UvTextKind::All, &mutated_uv) {
            let _ = uvtext::select_fields_to_mask(&mutated_uv, &doc);
        }

        let mutated_ns = apply_mutations(build_minimal_newstyle_data(), &mutations);
        let _ = newstyle::read_data(&mutated_ns);
        let _ = newstyle::read_icm(&mutated_ns);
    }
}

proptest! {
    #![proptest_config(fast_config(32))]

    #[test]
    fn mnova_cleaner_is_idempotent_and_preserves_layout(
        owner in ascii_string(b"abcdefghijklmnopqrstuvwxyz", 4..=12),
        comment in ascii_string(b"abcdefghijklmnopqrstuvwxyz0123456789 ", 4..=16),
        solvent in prop_oneof![Just("DMSO"), Just("CDCl3"), Just("MeOD")],
        version in prop_oneof![Just(6u32), Just(14u32)],
    ) {
        let doc = build_mnova_doc(&owner, &comment, solvent, version);
        let cleaned_once =
            clean_mnova_document(&doc).map_err(|e| TestCaseError::fail(e.to_string()))?;
        let cleaned_twice =
            clean_mnova_document(&cleaned_once).map_err(|e| TestCaseError::fail(e.to_string()))?;

        prop_assert_eq!(cleaned_once.len(), doc.len());
        prop_assert_eq!(&cleaned_twice, &cleaned_once);

        let owner_utf16be: Vec<u8> = owner.encode_utf16().flat_map(u16::to_be_bytes).collect();
        prop_assert!(!cleaned_once.windows(owner_utf16be.len()).any(|w| w == owner_utf16be));

        let embedded: Vec<u8> = mnova::parse_embedded(&cleaned_once)
            .map_err(|e| TestCaseError::fail(e.to_string()))?
            .into_iter()
            .flat_map(|e| e.text)
            .collect();
        prop_assert!(!embedded.windows(owner.len()).any(|w| w == owner.as_bytes()));

        let solvent_qt = qt(solvent);
        prop_assert!(cleaned_once.windows(solvent_qt.len()).any(|w| w == solvent_qt));

        let orig_measurements = mnova::parse_measurements(&doc);
        for (a, b) in orig_measurements {
            prop_assert_eq!(&cleaned_once[a..b], &doc[a..b]);
        }
    }

    #[test]
    fn openlab_zip_cleaner_is_idempotent_and_preserves_length_and_crc(
        sample_prefix in ascii_string(b"ABCDEFGHIJKLMNOPQRSTUVWYZ", 3..=6),
        sample_num in ascii_string(b"0123456789", 2..=4),
        login in ascii_string(b"abcdefghijklmnopqrstuvwxyz", 4..=10),
        deflate_acaml in any::<bool>(),
        deflate_ch in any::<bool>(),
    ) {
        let sample = format!("{sample_prefix}-{sample_num}");
        let acaml = build_acaml(&sample, &login);
        let ch = build_minimal_ch179(&sample, &login);
        let chk = {
            use sha1::Digest as _;
            sha1::Sha1::digest(&ch).to_vec()
        };
        let dx = build_zip(&[
            ("sequence.acaml", &acaml, deflate_acaml),
            ("DAD1.ch", &ch, deflate_ch),
            ("DAD1.ch.chk", &chk, false),
        ]);
        let orig_md5: String = {
            use md5::Digest as _;
            md5::Md5::digest(&dx)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let mfx = format!(
            "<Manifest><File Path=\"run.dx\" IdentifierAlgorithm=\"MD5\" Identifier=\"{orig_md5}\" /></Manifest>"
        )
        .into_bytes();

        let clean_once_fn =
            |zip_bytes: &[u8], mfx_bytes: &[u8]| -> Result<(Vec<u8>, Vec<u8>), written::Error> {
                let unpacked = written::unpack(&[("run.dx", zip_bytes), ("seq.mfx", mfx_bytes)])?;
                let mut masked = Vec::with_capacity(unpacked.len());
                for (key, data) in unpacked {
                    let m = mask_placed_values("openlab", &key, &data)?;
                    masked.push((key, m));
                }
                let mut files: Vec<(&str, &[u8])> =
                    vec![("run.dx", zip_bytes), ("seq.mfx", mfx_bytes)];
                files.extend(masked.iter().map(|(k, v)| (k.as_str(), v.as_slice())));
                let mut packed = written::pack(&files)?;
                assert_eq!(packed.len(), 2);
                let out_dx = packed.remove(0).1.into_owned();
                let out_mfx = packed.remove(0).1.into_owned();
                Ok((out_dx, out_mfx))
            };

        let (once, once_mfx) =
            clean_once_fn(&dx, &mfx).map_err(|e| TestCaseError::fail(e.to_string()))?;
        let (twice, twice_mfx) =
            clean_once_fn(&once, &once_mfx).map_err(|e| TestCaseError::fail(e.to_string()))?;

        prop_assert_eq!(once.len(), dx.len());
        prop_assert_eq!(once_mfx.len(), mfx.len());
        prop_assert_eq!(&twice, &once);
        prop_assert_eq!(&twice_mfx, &once_mfx);

        let expected_md5: String = {
            use md5::Digest as _;
            md5::Md5::digest(&once)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        prop_assert!(
            once_mfx
                .windows(expected_md5.len())
                .any(|w| w == expected_md5.as_bytes())
        );

        let parsed = ZipArchive::parse(&once).map_err(|e| TestCaseError::fail(e.to_string()))?;
        let stored_crcs = zip_entry_crcs(&once);
        prop_assert_eq!(stored_crcs.len(), 3);
        for (name, local_crc, central_crc) in stored_crcs {
            let bytes = parsed
                .read_by_name(&name)
                .map_err(|e| TestCaseError::fail(e.to_string()))?
                .unwrap();
            let actual_crc = crc32fast::hash(&bytes);
            prop_assert_eq!(local_crc, actual_crc);
            prop_assert_eq!(central_crc, actual_crc);
        }

        let acaml_after = parsed
            .read_by_name("sequence.acaml")
            .map_err(|e| TestCaseError::fail(e.to_string()))?
            .unwrap();
        prop_assert!(!acaml_after.windows(sample.len()).any(|w| w == sample.as_bytes()));
        prop_assert!(!acaml_after.windows(login.len()).any(|w| w == login.as_bytes()));

        let ch_after = parsed
            .read_by_name("DAD1.ch")
            .map_err(|e| TestCaseError::fail(e.to_string()))?
            .unwrap();
        let sample_u16 = encode_utf16le(&sample);
        let login_u16 = encode_utf16le(&login);
        prop_assert!(!ch_after.windows(sample_u16.len()).any(|w| w == sample_u16));
        prop_assert!(!ch_after.windows(login_u16.len()).any(|w| w == login_u16));

        let chk_after = parsed
            .read_by_name("DAD1.ch.chk")
            .map_err(|e| TestCaseError::fail(e.to_string()))?
            .unwrap();
        use sha1::Digest as _;
        let digest = sha1::Sha1::digest(&ch_after);
        prop_assert_eq!(chk_after.as_ref(), digest.as_slice());
    }

    #[test]
    fn text_and_binary_written_cleaners_are_idempotent(
        sample in ascii_string(b"ABCDEFGHIJKLMNOPQRSTUVWYZ0123456789", 4..=12),
        owner in ascii_string(b"abcdefghijklmnopqrstuvwxyz", 4..=10),
    ) {
        let cases: Vec<(&str, &str, Vec<u8>, Vec<u8>)> = vec![
            (
                "bruker",
                "acqus",
                format!("##TITLE= {sample}\n##OWNER= {owner}\n$$ /data/{owner}/1/acqus\n")
                    .into_bytes(),
                owner.as_bytes().to_vec(),
            ),
            (
                "waters",
                "_HEADER.TXT",
                format!("$$ Sample Description: {sample}\n$$ User Name: {owner}\n").into_bytes(),
                owner.as_bytes().to_vec(),
            ),
            (
                "masshunter",
                "AcqData/sample_info.xml",
                format!(
                    "<SampleInfo><Field><Name>OperatorName</Name><Value>{owner}</Value></Field></SampleInfo>"
                )
                    .into_bytes(),
                owner.as_bytes().to_vec(),
            ),
            (
                "omnic",
                "ir.spa",
                build_minimal_omnic(&sample),
                sample.as_bytes().to_vec(),
            ),
            (
                "andi",
                "run.cdf",
                build_minimal_cdf(&sample),
                sample.as_bytes().to_vec(),
            ),
            (
                "openlab",
                "DAD1.ch",
                build_minimal_ch179(&sample, &owner),
                encode_utf16le(&owner),
            ),
        ];

        for (format, path, bytes, forbidden) in cases {
            let once = mask_placed_values(format, path, &bytes)
                .map_err(|e| TestCaseError::fail(format!("{format}/{path}: {e}")))?;
            let twice = mask_placed_values(format, path, &once)
                .map_err(|e| TestCaseError::fail(format!("{format}/{path}: {e}")))?;
            prop_assert_eq!(once.len(), bytes.len());
            prop_assert_eq!(&twice, &once);
            prop_assert!(
                !once.windows(forbidden.len()).any(|w| w == forbidden),
                "{format}/{path} still contained unmasked bytes"
            );
        }
    }
}
