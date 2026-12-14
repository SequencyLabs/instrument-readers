#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::common::{
    be32, build_acaml, build_compound_file, build_zip, chemstation_ch, chromeleon_signal,
    clean_mnova_document, encode_utf16le, mask_placed_values, mnova_file_entry, mnova_row, qt,
    waters_idx_record,
};
use crate::tests::support::netcdf_builder::{AttrSpec, NetCdfBuilder, f32_bytes};
use crate::tests::support::omnic::{key2, spa};
use proptest::prelude::*;
use sequency_instruments::andi;
use sequency_instruments::andi::{NcType, NetCdfVersion};
use sequency_instruments::bruker;
use sequency_instruments::chemstation;
use sequency_instruments::chromeleon;
use sequency_instruments::masshunter::{self, MassHunterBinner, MassHunterScan};
use sequency_instruments::minmax_bins;
use sequency_instruments::mnova;
use sequency_instruments::newstyle;
use sequency_instruments::ole::{self, CompoundFile};
use sequency_instruments::omnic;
use sequency_instruments::openlab;
use sequency_instruments::shimadzu;
use sequency_instruments::thermo;
use sequency_instruments::uvspe;
use sequency_instruments::uvtext;
use sequency_instruments::waters::{self, WatersBundleFile};
use sequency_instruments::written;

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

#[derive(Debug, Clone)]
enum Mutation {
    Overwrite(usize, Vec<u8>),
    Insert(usize, Vec<u8>),
    Delete(usize, usize),
    Truncate(usize),
}

fn mutation_strategy() -> impl Strategy<Value = Mutation> {
    let word = prop_oneof![
        Just(0u32),
        Just(1),
        Just(0x7FFF_FFFF),
        Just(0xFFFF_FFFE),
        Just(u32::MAX),
        any::<u32>()
    ];
    let bytes = prop_oneof![
        prop::collection::vec(any::<u8>(), 1..2),
        word.clone().prop_map(|w| w.to_be_bytes().to_vec()),
        word.prop_map(|w| w.to_le_bytes().to_vec()),
    ];
    prop_oneof![
        (any::<usize>(), bytes).prop_map(|(pos, b)| Mutation::Overwrite(pos, b)),
        (any::<usize>(), prop::collection::vec(any::<u8>(), 1..16))
            .prop_map(|(pos, b)| Mutation::Insert(pos, b)),
        (any::<usize>(), 1usize..32).prop_map(|(pos, n)| Mutation::Delete(pos, n)),
        (0usize..4096).prop_map(Mutation::Truncate),
    ]
}

fn apply_mutations(seed: &[u8], mutations: &[Mutation]) -> Vec<u8> {
    let mut buf = seed.to_vec();
    for m in mutations {
        let at = |pos: usize, room: usize| pos % (buf.len() + 1).saturating_sub(room).max(1);
        match m {
            Mutation::Overwrite(pos, bytes) if buf.len() >= bytes.len() => {
                let i = at(*pos, bytes.len());
                buf[i..i + bytes.len()].copy_from_slice(bytes);
            }
            Mutation::Insert(pos, bytes) => {
                let i = at(*pos, 0);
                buf.splice(i..i, bytes.iter().copied());
            }
            Mutation::Delete(pos, n) => {
                let i = at(*pos, 0);
                buf.drain(i..(i + n).min(buf.len()));
            }
            Mutation::Truncate(len) => buf.truncate(len % (buf.len() + 1)),
            Mutation::Overwrite(..) => {}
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
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.dim("point_number", 4);
    b.global_attr("sample_name", AttrSpec::Chars(sample));
    let points = f32_bytes(&[1.0, 2.5, 1.5, 0.25]);
    b.add_var("ordinate_values", vec![0], vec![], NcType::Float, points);
    b.build()
}

fn build_minimal_ch() -> Vec<u8> {
    let mut buf = chemstation_ch(b"130", 0.5, &[]);
    buf.extend([0x10, 3]);
    buf.extend([10i16, 20, -5].iter().flat_map(|d| d.to_be_bytes()));
    buf
}

fn build_minimal_ch179(sample: &str, operator: &str) -> Vec<u8> {
    let mut buf = chemstation_ch(
        b"179",
        0.0,
        &[
            (0x35A, sample),
            (0x559, "sample desc"),
            (0x758, operator),
            (0xA0E, "METHOD.M"),
            (0xC11, "HPLC-1"),
        ],
    );
    buf.extend([1.0f64, 2.0, 3.0, 4.0].iter().flat_map(|v| v.to_le_bytes()));
    buf
}

fn build_minimal_chromeleon() -> Vec<u8> {
    chromeleon_signal("UV_VIS_1", 1.0, 1.0, &[(1, 10), (1, 20)])
}

fn build_minimal_omnic(title: &str) -> Vec<u8> {
    let points: Vec<u8> = [0.1f32, 0.5, 0.9, 0.2]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    spa(
        title.as_bytes(),
        &[(2, 0, &key2(4, 17, 4000.0, 400.0)), (3, 0, &points)],
    )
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
    buf[0x22..0x24].copy_from_slice(&8u16.to_le_bytes());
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
        b"##TITLE= Synthetic\n##$NUC1= <1H>\n##$SFO1= 400.13\n##$SW= 16\n##$NS= 16\n".to_vec();
    let procs = b"##$SI= 8\n##$SF= 400.13\n##$SW_p= 6402.08\n##$OFFSET= 12\n##$BYTORDP= 0\n##$DTYPP= 0\n##$NC_proc= 0\n".to_vec();
    let mut data_1r = Vec::with_capacity(32);
    for v in [0i32, 10, 50, 200, 50, 10, 0, -5] {
        data_1r.extend_from_slice(&v.to_le_bytes());
    }
    (acqus, procs, data_1r)
}

fn build_minimal_waters_idx_dat() -> (Vec<u8>, Vec<u8>) {
    let dat = [100u16, 200, 300, 400]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    (waters_idx_record(0, 2, 0.5).to_vec(), dat)
}

fn build_one_acaml(sample: &str, login: &str) -> Vec<u8> {
    build_acaml(
        &[("run1", sample, "Sample", "2026-01-01T00:00:00Z", "Complete")],
        login,
    )
}

fn build_minimal_uvtext() -> &'static [u8] {
    b"Index\tWavelength (nm)\tAbs\n1\t200.0\t0.12\n2\t250.0\t0.45\n"
}

fn build_minimal_newstyle_data() -> &'static [u8] {
    b"<Data unit=\"mAu\" count=\"4\">0.10 0.50 4.25 1.10</Data>"
}

#[test]
fn a_bundle_with_an_unreadable_file_is_refused() {
    let ch = build_minimal_ch179("SAMP01", "alice");
    let empty = &ch[..0x1800];
    let truncated = &ch[..0x1000];
    let header_only = chemstation::read_ch(empty).unwrap();
    assert!(header_only.traces.is_empty());
    assert_eq!(header_only.sample_name.as_deref(), Some("SAMP01"));
    assert!(chemstation::read_bundle(&[("DAD1A.ch", &ch), ("DAD1B.ch", empty)]).is_ok());
    for bad in [
        &[("DAD1A.ch", &ch[..]), ("DAD1B.ch", truncated)][..],
        &[("DAD1A.ch", &ch[..]), ("MSD1.ms", b"not an MS file")],
        &[("DAD1A.ch", &ch[..]), ("sample.xml", b"<Sample><Name>")],
    ] {
        assert!(chemstation::read_bundle(bad).is_err());
    }
    let dx = |second: &[u8]| build_zip(&[("DAD1A.ch", &ch, false), ("DAD1B.ch", second, false)]);
    assert!(openlab::read_dx(&dx(&ch)).is_ok());
    assert!(openlab::read_dx(&dx(truncated)).is_err());
}

#[test]
fn seeds_parse() {
    let ole_seed = build_compound_file(&[
        ("File Property", b"SampleName\0test\0"),
        ("LSS Data/PDA Data/Ch1", &[0u8; 64]),
    ]);
    CompoundFile::parse(&ole_seed).unwrap();

    let cdf_seed = build_minimal_cdf("SAMP01");
    andi::document::parse(&cdf_seed).unwrap();
    andi::read_cdf(&cdf_seed).unwrap();

    chemstation::read_ch(&build_minimal_ch()).unwrap();
    written::read(
        written::Format::OpenLab,
        "DAD1.ch",
        &build_minimal_ch179("SAMP01", "alice"),
    )
    .unwrap();
    chromeleon::read_signal(&build_minimal_chromeleon()).unwrap();
    omnic::read_spa(&build_minimal_omnic("Sample IR Spectrum")).unwrap();

    let acaml_seed = build_one_acaml("SAMP01", "alice");
    openlab::read_acaml(&acaml_seed).unwrap();
    let zip_seed = build_zip(&[
        ("sequence.acaml", &acaml_seed, true),
        ("DAD1.ch", &build_minimal_ch179("SAMP01", "alice"), false),
    ]);
    openlab::read_dx(&zip_seed).unwrap();

    let mnova_seed = build_mnova_doc("zhangsan", "sample note", "DMSO", 14);
    assert!(!mnova::parse_embedded(&mnova_seed).unwrap().is_empty());
    assert!(!mnova::parse_rows(&mnova_seed).unwrap().is_empty());

    let thermo_seed = build_minimal_thermo_run("LAB\\alice", "SAMP01");
    thermo::read_raw(&thermo_seed).unwrap();
    written::read(written::Format::Thermo, "run.raw", &thermo_seed).unwrap();

    let mh_seg = build_minimal_masshunter_profile_segment();
    let cal = [0.001, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    masshunter::decode_profile_spectrum(&mh_seg, 32, &cal, None).unwrap();

    let (acqus_seed, procs_seed, data_1r_seed) = build_minimal_bruker_pdata();
    bruker::read(bruker::Experiment {
        acqus: Some(&acqus_seed),
        procs: Some(&procs_seed),
        data_1r: Some(&data_1r_seed),
        title: None,
    })
    .unwrap();

    let (w_idx, w_dat) = build_minimal_waters_idx_dat();
    let w_hdr = b"$$ Sample Description: test\n$$ Instrument: SQD2\n";
    waters::read_bundle(&[
        ("_HEADER.TXT", w_hdr.as_slice()),
        ("_FUNC001.IDX", w_idx.as_slice()),
        ("_FUNC001.DAT", w_dat.as_slice()),
    ])
    .unwrap();

    uvtext::read(build_minimal_uvtext()).unwrap();
    newstyle::read_data(build_minimal_newstyle_data()).unwrap();
}

proptest! {
    #![proptest_config(fast_config(64))]

    #[test]
    fn arbitrary_bytes_never_panic(
        data in prop::collection::vec(any::<u8>(), 0..2048),
        other in prop::collection::vec(any::<u8>(), 0..256),
        ext in prop::sample::select(&[
            "", "a.lcd", "a.lcm", "a.cdf", "a.acaml", "a.rx", "a.dx", "a.ch", "a.ms", "a.raw",
            "a.sld", "a.spa", "a.mnova", "a.Data", "a.icm", "a.txt", "acqus", "procs", "_HEADER.TXT",
        ][..]),
        start in 0usize..2048,
        end in 0usize..2048,
        points in prop::collection::vec((any::<f64>(), any::<f64>()), 0..64),
        bins in 0usize..128,
        num_points in 0u32..4096,
        bin_width in 1e-3f64..10.0,
        max_mz in 0f64..5000.0,
        polarity_width in any::<f64>(),
    ) {
        let name = if ext.is_empty() { None } else { Some(ext) };
        let _ = sequency_instruments::detect(name, &data);
        let _ = sequency_instruments::read(name, &data);
        let _ = sequency_instruments::read_files(&[(ext, &data)]);

        if let Ok(ole) = CompoundFile::parse(&data) {
            for info in ole.streams().iter().take(16) {
                let _ = ole.stream(&info.name);
            }
        }

        let _ = shimadzu::read_lcd(&data);

        let extents = [(0, 64), (128, 256), (512, 600)];
        let _ = ole::place(&extents, start, end);

        let text = String::from_utf8_lossy(&data);
        let _ = bruker::parse_acqus(&text);
        let all = bruker::Experiment {
            acqus: Some(&data),
            procs: Some(&data),
            data_1r: Some(&data),
            title: Some(&data),
        };
        let _ = bruker::read(all);
        let _ = bruker::read(bruker::Experiment { acqus: Some(&data), ..bruker::Experiment::default() });
        let _ = bruker::extract_integrals(&data, all);
        let _ = bruker::extract_peaks(Some(&data), all, 8);
        let _ = bruker::document::read_document(&[("acqus", &data), ("fid", &data), ("pdata/1/procs", &data), ("pdata/1/1r", &data)]);
        let _ = minmax_bins(&points, bins);

        let _ = chemstation::read_ms(&data);
        let _ = chemstation::read_bundle(&[("DAD1A.ch", &data), ("data.ms", &data)]);

        let _ = chromeleon::signal_name(&data);
        let _ = chromeleon::read_bundle(&[("UV.raw", &data), ("header.xml", &data)]);
        let _ = chromeleon::parse_header(&data);
        let _ = chromeleon::logins(&data);

        let _ = masshunter::read_bundle(&[
            ("AcqData/MSScan.bin", &data),
            ("AcqData/MSScan.xsd", &other),
            ("AcqData/MSProfile.bin", &data),
            ("AcqData/sample_info.xml", &other),
        ]);
        let _ = masshunter::parse_profile_scans(&data, &other, Some(&other), Some(&data), Some(&other));
        let _ = sequency_instruments::written::clean(&[
            ("r.d/AcqData/a.m/1_1.stg", &data),
            ("r.d/AcqData/dad1.cd", &data),
        ]);
        let cal = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let _ = masshunter::decode_profile_spectrum(&data, num_points, &cal, None);
        let _ = masshunter::parse_run(
            Some(&other),
            Some(&other),
            Some(&other),
            Some(&other),
            Some(&other),
        );
        let _ = masshunter::parse_worklist(&other);

        let scan = MassHunterScan {
            minutes: 0.5,
            polarity: sequency_instruments::Polarity::Positive,
            tic: 100.0,
            offset: 0,
            length: data.len() as u64,
            points: num_points,
            calibration: cal,
            flags: None,
        };
        if let Ok(mut binner) = MassHunterBinner::new(vec![scan], 16, bin_width, max_mz, 1024) {
            if binner.wanted().is_some() {
                let _ = binner.feed(&data);
            }
            let _ = binner.finish();
        }

        let _ = thermo::ms_header(&data);
        let _ = thermo::decode_scan_range(&data, &other);
        let _ = thermo::decode_scan_index(&data);
        let _ = thermo::decode_peak_record(&data);
        let _ = thermo::decode_peak_pairs(&data);

        let _ = openlab::parse_rx_peaks(&data);
        let _ = openlab::read_bundle(&[
            ("sequence.acaml", &data),
            ("run1.rx", &data),
            ("run1.dx", &data),
        ]);

        let _ = omnic::read_spa(&data);

        if let Ok(doc) = uvspe::parse_document(&data) {
            let _ = uvspe::select_fields_to_mask(&doc);
        }

        let _ = newstyle::read_bundle(&[("run.Data", &data), ("m.icm", &other)]);

        let _ = uvtext::parse_sca_peaks(&data, 10);
        let _ = uvtext::parse_txt_header(&data);

        let _ = waters::read_header(&data);
        let waters_files = [
            ("_HEADER.TXT", data.as_slice()),
            ("_extern.inf", other.as_slice()),
            ("_FUNC001.IDX", data.as_slice()),
            ("_FUNC001.DAT", other.as_slice()),
        ];
        let _ = waters::read_bundle(&waters_files);
        let _ = waters::parse_polarities(&waters_files, polarity_width);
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
        let cases: &[(written::Format, &str)] = &[
            (written::Format::Andi, "run.cdf"),
            (written::Format::Shimadzu, "run.lcd"),
            (written::Format::Bruker, "acqus"),
            (written::Format::Bruker, "title"),
            (written::Format::Bruker, "audit.xml"),
            (written::Format::Bruker, "info.txt"),
            (written::Format::Waters, "_HEADER.TXT"),
            (written::Format::Waters, "_extern.inf"),
            (written::Format::Waters, "_inlet.inf"),
            (written::Format::Waters, "_HISTORY.INF"),
            (written::Format::MassHunter, "AcqData/sample_info.xml"),
            (written::Format::MassHunter, "AcqData/qualresult.bin"),
            (written::Format::Chromeleon, "run.cmd"),
            (written::Format::Chromeleon, "header.xml"),
            (written::Format::Chromeleon, "UV.raw"),
            (written::Format::Chromeleon, "slice"),
            (written::Format::Thermo, "run.raw"),
            (written::Format::Thermo, "seq.sld"),
            (written::Format::Omnic, "ir.spa"),
            (written::Format::Uv, "scan.all"),
            (written::Format::Uv, "scan.sca"),
            (written::Format::Uv, "scan.txt"),
            (written::Format::Uv, "scan.xls"),
            (written::Format::Uv, "scan.spe"),
            (written::Format::OpenLab, "sequence.acaml"),
            (written::Format::OpenLab, "run.ch"),
            (written::Format::OpenLab, "run.dx!10/audittrail"),
            (written::Format::Mnova, "doc.mnova"),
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
            }
        }
        if written::read(written::Format::Uv, "scan.spe", &data).is_ok() {
            prop_assert!(written::measure::measured(&[("scan.spe", &data)], "scan.spe").is_ok());
        }
    }

    #[test]
    fn a_uv_spe_measure_ignores_only_its_operators(
        records in prop::collection::vec(prop::collection::vec(any::<u8>(), 525), 0..4),
        header in prop::collection::vec(any::<u8>(), 1050),
        flip in any::<prop::sample::Index>(),
    ) {
        let data = [header, records.concat()].concat();
        let measured = |d: &[u8]| written::measure::measured(&[("scan.spe", d)], "scan.spe");
        let Ok(typed) = uvspe::parse_document(&data).map(|doc| uvspe::select_fields_to_mask(&doc)) else {
            return Ok(());
        };
        let mut masked = data.clone();
        for f in &typed {
            masked[f.start..f.end].fill(b'X');
        }
        prop_assert_eq!(measured(&masked).unwrap(), measured(&data).unwrap());
        let i = flip.index(data.len());
        if !typed.iter().any(|f| (f.start..f.end).contains(&i)) {
            let mut moved = data.clone();
            moved[i] ^= 1;
            if let Ok(m) = measured(&moved) {
                prop_assert_ne!(m, measured(&data).unwrap());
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
        let _ = CompoundFile::parse(&mutated_ole);
        let _ = shimadzu::read_lcd(&mutated_ole);
        let _ = shimadzu::read_lcm(&mutated_ole);
        let _ = shimadzu::parse_run(&mutated_ole);
        let _ = written::read(written::Format::Shimadzu, "run.lcd", &mutated_ole);

        let cdf_seed = build_minimal_cdf("SAMP01");
        let mutated_cdf = apply_mutations(&cdf_seed, &mutations);
        let _ = andi::document::parse(&mutated_cdf);
        let _ = andi::parse_cdf(&mutated_cdf);
        let _ = andi::read_cdf(&mutated_cdf);
        let _ = written::read(written::Format::Andi, "run.cdf", &mutated_cdf);

        let ch_seed = build_minimal_ch();
        let mutated_ch = apply_mutations(&ch_seed, &mutations);
        let _ = chemstation::read_ch(&mutated_ch);

        let ch179_seed = build_minimal_ch179("SAMP01", "alice");
        let mutated_ch179 = apply_mutations(&ch179_seed, &mutations);
        let _ = written::read(written::Format::OpenLab, "DAD1.ch", &mutated_ch179);

        let chr_seed = build_minimal_chromeleon();
        let mutated_chr = apply_mutations(&chr_seed, &mutations);
        let _ = chromeleon::decode_signal(&mutated_chr);
        let _ = chromeleon::read_signal(&mutated_chr);

        let spa_seed = build_minimal_omnic("Sample IR Spectrum");
        let mutated_spa = apply_mutations(&spa_seed, &mutations);
        let _ = omnic::read_spa(&mutated_spa);
        let _ = written::read(written::Format::Omnic, "ir.spa", &mutated_spa);

        let acaml_seed = build_one_acaml("SAMP01", "alice");
        let mutated_acaml = apply_mutations(&acaml_seed, &mutations);
        let _ = openlab::parse_acaml(&mutated_acaml);
        let _ = openlab::read_acaml(&mutated_acaml);
        let _ = written::read(written::Format::OpenLab, "sequence.acaml", &mutated_acaml);

        let zip_seed = build_zip(&[
            ("sequence.acaml", &acaml_seed, true),
            ("DAD1.ch", &ch179_seed, false),
        ]);
        let mutated_zip = apply_mutations(&zip_seed, &mutations);
        let _ = openlab::read_dx(&mutated_zip);
        let _ = openlab::read_rx(&mutated_zip);
        let _ = written::unpack(&[("run.dx", &mutated_zip)]);
        let _ = written::pack(&[("run.dx", &mutated_zip)]);

        let mnova_seed = build_mnova_doc("zhangsan", "sample note", "DMSO", 14);
        let mutated_mnova = apply_mutations(&mnova_seed, &mutations);
        let _ = mnova::parse_embedded(&mutated_mnova);
        let _ = mnova::parse_rows(&mutated_mnova);
        let _ = mnova::parse_measurements(&mutated_mnova);
        let _ = mnova::parse_spectra(&mutated_mnova);
        let _ = mnova::parse_j2k_frames(&mutated_mnova);
        let _ = mnova::document(&mutated_mnova);
        let _ = written::read(written::Format::Mnova, "doc.mnova", &mutated_mnova);
        let _ = written::compressed("doc.mnova", &mutated_mnova);
        let _ = written::unpack(&[("doc.mnova", &mutated_mnova)]);
        let _ = written::pack(&[("doc.mnova", &mutated_mnova)]);

        let thermo_seed = build_minimal_thermo_run("LAB\\alice", "SAMP01");
        let mutated_thermo = apply_mutations(&thermo_seed, &mutations);
        let _ = thermo::parse_sequence(&mutated_thermo);
        let _ = thermo::read_raw(&mutated_thermo);
        let _ = written::read(written::Format::Thermo, "run.raw", &mutated_thermo);
        let _ = written::read(written::Format::Chromeleon, "slice", &mutated_thermo);

        let mh_seg = build_minimal_masshunter_profile_segment();
        let mutated_mh = apply_mutations(&mh_seg, &mutations);
        let cal = [0.001, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let _ = masshunter::decode_profile_spectrum(&mutated_mh, 32, &cal, None);

        let (acqus_seed, procs_seed, data_1r_seed) = build_minimal_bruker_pdata();
        let mutated_procs = apply_mutations(&procs_seed, &mutations);
        let mutated_1r = apply_mutations(&data_1r_seed, &mutations);
        let _ = bruker::read(bruker::Experiment {
            acqus: Some(&acqus_seed),
            procs: Some(&mutated_procs),
            data_1r: Some(&mutated_1r),
            title: None,
        });
        let mutated_acqus = apply_mutations(&acqus_seed, &mutations);
        let _ = bruker::read(bruker::Experiment {
            acqus: Some(&mutated_acqus),
            ..bruker::Experiment::default()
        });

        let (w_idx, w_dat) = build_minimal_waters_idx_dat();
        let m_idx = apply_mutations(&w_idx, &mutations);
        let m_dat = apply_mutations(&w_dat, &mutations);
        let w_hdr = b"$$ Sample Description: test\n$$ Instrument: SQD2\n";
        let _ = waters::read_bundle(&[
            ("_HEADER.TXT", w_hdr.as_slice()),
            ("_FUNC001.IDX", m_idx.as_slice()),
            ("_FUNC001.DAT", m_dat.as_slice()),
        ]);
        let _ = waters::parse_polarities(
            &[
                ("_HEADER.TXT", w_hdr.as_slice()),
                ("_FUNC001.IDX", m_idx.as_slice()),
                ("_FUNC001.DAT", m_dat.as_slice()),
            ],
            0.5,
        );

        let mutated_uv = apply_mutations(build_minimal_uvtext(), &mutations);
        let _ = uvtext::parse_table(&mutated_uv);
        let _ = uvtext::read(&mutated_uv);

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
        let cleaned_once = match clean_mnova_document(&doc) {
            Err(written::Error::Refused(written::Refusal::TooTight)) => return Ok(()),
            found => found.map_err(|e| TestCaseError::fail(e.to_string()))?,
        };
        let cleaned_twice =
            clean_mnova_document(&cleaned_once).map_err(|e| TestCaseError::fail(e.to_string()))?;

        prop_assert_eq!(cleaned_once.len(), doc.len());
        prop_assert_eq!(&cleaned_twice, &cleaned_once);

        let owner_row = qt(&owner);
        let rows = |data: &[u8]| data.windows(owner_row.len()).filter(|w| *w == owner_row.as_slice()).count();
        prop_assert!(rows(&cleaned_once) < rows(&doc));

        let embedded: Vec<u8> = mnova::parse_embedded(&cleaned_once)
            .map_err(|e| TestCaseError::fail(e.to_string()))?
            .into_iter()
            .flat_map(|e| e.text)
            .collect();
        let owner_line = format!("##OWNER= {owner}");
        prop_assert!(!embedded.windows(owner_line.len()).any(|w| w == owner_line.as_bytes()));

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
        let acaml = build_one_acaml(&sample, &login);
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
                    let m = mask_placed_values(written::Format::OpenLab, &key, &data)?;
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

        let members = written::unpack(&[("run.dx", &once), ("seq.mfx", &once_mfx)])
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let member = |name: &str| -> &[u8] {
            members
                .iter()
                .find(|(key, _)| key.split_once('/').is_some_and(|(_, m)| m == name))
                .map(|(_, bytes)| bytes.as_slice())
                .unwrap()
        };
        let stored_crcs = zip_entry_crcs(&once);
        prop_assert_eq!(stored_crcs.len(), 3);
        for (name, local_crc, central_crc) in stored_crcs {
            let actual_crc = crc32fast::hash(member(&name));
            prop_assert_eq!(local_crc, actual_crc);
            prop_assert_eq!(central_crc, actual_crc);
        }

        let acaml_after = member("sequence.acaml");
        prop_assert!(acaml_after.windows(sample.len()).any(|w| w == sample.as_bytes()));
        prop_assert!(!acaml_after.windows(login.len()).any(|w| w == login.as_bytes()));

        let ch_after = member("DAD1.ch");
        let sample_u16 = encode_utf16le(&sample);
        let login_u16 = encode_utf16le(&login);
        prop_assert!(ch_after.windows(sample_u16.len()).any(|w| w == sample_u16));
        prop_assert!(!ch_after.windows(login_u16.len()).any(|w| w == login_u16));

        let chk_after = member("DAD1.ch.chk");
        use sha1::Digest as _;
        let digest = sha1::Sha1::digest(ch_after);
        prop_assert_eq!(chk_after, digest.as_slice());
    }

    #[test]
    fn text_and_binary_written_cleaners_are_idempotent(
        sample in ascii_string(b"ABCDEFGHIJKLMNOPQRSTUVWYZ0123456789", 4..=12),
        owner in ascii_string(b"abcdefghijklmnopqrstuvwxyz", 4..=10),
    ) {
        let cases: Vec<(written::Format, &str, Vec<u8>, Vec<u8>)> = vec![
            (written::Format::Bruker,
                "acqus",
                format!("##TITLE= {sample}\n##OWNER= {owner}\n").into_bytes(),
                owner.as_bytes().to_vec(),
            ),
            (written::Format::Waters,
                "_HEADER.TXT",
                format!("$$ Sample Description: {sample}\n$$ User Name: {owner}\n").into_bytes(),
                owner.as_bytes().to_vec(),
            ),
            (written::Format::MassHunter,
                "AcqData/sample_info.xml",
                format!(
                    "<SampleInfo><Field><Name>OperatorName</Name><Value>{owner}</Value></Field></SampleInfo>"
                )
                    .into_bytes(),
                owner.as_bytes().to_vec(),
            ),
            (written::Format::Omnic,
                "ir.spa",
                build_minimal_omnic(&sample),
                Vec::new(),
            ),
            (written::Format::Andi,
                "run.cdf",
                build_minimal_cdf(&sample),
                Vec::new(),
            ),
            (written::Format::OpenLab,
                "DAD1.ch",
                build_minimal_ch179(&sample, &owner),
                encode_utf16le(&owner),
            ),
        ];

        for (format, path, bytes, forbidden) in cases {
            let once = mask_placed_values(format, path, &bytes)
                .map_err(|e| TestCaseError::fail(format!("{format:?}/{path}: {e}")))?;
            let twice = mask_placed_values(format, path, &once)
                .map_err(|e| TestCaseError::fail(format!("{format:?}/{path}: {e}")))?;
            prop_assert_eq!(once.len(), bytes.len());
            prop_assert_eq!(&twice, &once);
            let count = |data: &[u8]| {
                data.windows(forbidden.len().max(1))
                    .filter(|w| *w == forbidden.as_slice())
                    .count()
            };
            prop_assert!(
                forbidden.is_empty() || count(&once) < count(&bytes),
                "{format:?}/{path} still contained unmasked bytes"
            );
        }
    }
}
