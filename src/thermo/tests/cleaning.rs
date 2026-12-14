use super::{Log, Method, Raw, file_header, fixed, pstr, put, seq_row, utf16};
use crate::thermo::parse_document;
use crate::thermo::types::FILE_TYPE_SLD;
use crate::{Kind, written};

fn audit_log() -> Log {
    let widths = [20, 30, 20, 20, 20];
    let record = |time: f32, texts: [&str; 5]| -> Vec<u8> {
        let texts = texts.iter().zip(widths).flat_map(|(t, w)| fixed(t, 2 * w));
        time.to_le_bytes().into_iter().chain(texts).collect()
    };
    Log {
        fields: ["User", "Message", "Text", "Property name", "Property value"]
            .into_iter()
            .zip(widths)
            .map(|(label, width)| (13, width as u32, label))
            .collect(),
        records: 2,
        bytes: [
            record(
                0.1,
                [
                    "LAB\\audit_user",
                    "Started by 王小明",
                    "AuditDetail",
                    "UserName",
                    "SecretOperator",
                ],
            ),
            record(0.2, ["", "", "", "Flow.Nominal", "1.000"]),
        ]
        .concat(),
    }
}

fn lab<'a>(edit: impl FnOnce(&mut Raw<'a>)) -> Vec<u8> {
    let mut raw = Raw {
        logins: ["LAB\\chemist", "王小明", "Xcalibur_System", "PC\\TSQ9610"],
        row: vec![
            (1, "王小明样品-01"),
            (3, "备注-测试"),
            (11, "C:\\TraceFinderData\\Projects\\17F\\sample.raw"),
            (12, "C:\\TraceFinderData\\Projects\\17F"),
        ],
        method: Some(Method::default()),
        aux: Some(audit_log()),
        ..Raw::default()
    };
    edit(&mut raw);
    raw.build()
}

fn method<'a>(edit: impl FnOnce(&mut Method<'a>)) -> Vec<u8> {
    lab(|r| edit(r.method.as_mut().unwrap()))
}

const SII_WITH_NOTES: &str = concat!(
    "<?xml version=\"1.0\" standalone=\"yes\"?><?note by Alice Smith?><!DOCTYPE CmData>",
    "<CmData xmlns:n=\"urn:notes\"><!-- by Alice Smith --><n:Analyst>Alice Smith</n:Analyst>",
    "<Property Name=\"UserName\" Value=\"AliceChemist\" n:note=\"Alice\"/>",
    "<Property Name=\"Unlisted\" Value=\"Alice Smith\"/></CmData>"
);

fn sld_row(sample: &str, comment: &str, file: &str) -> Vec<u8> {
    seq_row(&[
        (1, sample),
        (3, comment),
        (11, file),
        (12, "C:\\数据\\王小明"),
    ])
}

fn sld(version: u32) -> Vec<u8> {
    let rows = [
        sld_row("TBP-001", "测试样品", "C:\\数据\\王小明\\TBP-001.raw"),
        sld_row("TBP-002", "", "TBP-002.raw"),
    ];
    let mut out = file_header(
        FILE_TYPE_SLD,
        ["LAB\\alice", "王小明", "LAB\\bob", "OPERATOR01"],
    );
    for w in [1, version, 0] {
        out.extend(w.to_le_bytes());
    }
    out.extend((0..21).flat_map(|_| 80i16.to_le_bytes()));
    out.extend((0..21u16).flat_map(u16::to_le_bytes));
    out.extend(0u32.to_le_bytes());
    for heading in ["Study", "Client", "实验室", "Company", "Phone"] {
        out.extend(pstr(heading));
    }
    out.extend([0u8; 64]);
    out.extend((rows.len() as u32).to_le_bytes());
    out.extend(rows.concat());
    if version == 4 {
        out.extend(0u32.to_le_bytes());
    }
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> usize {
    memchr::memmem::find(haystack, needle).expect("needle")
}

fn span(haystack: &[u8], needle: &[u8]) -> (usize, usize) {
    let at = find(haystack, needle);
    (at, at + needle.len())
}

fn clean_single(name: &str, data: &[u8]) -> Vec<u8> {
    let mut cleaned = written::clean(&[(name, data)]).expect(name);
    assert_eq!(cleaned.len(), 1);
    let copy = cleaned.remove(0).changed;
    let shipped = written::measure::Shipped {
        lab: data,
        path: name,
        copy: copy.as_deref(),
    };
    let changed = written::measure::changed(&[shipped]).expect(name);
    assert!(changed.is_empty(), "{name}: {changed:?}");
    copy.unwrap_or_else(|| data.to_vec())
}

#[test]
fn a_run_or_sequence_cleans_to_a_file_that_reparses_with_only_its_persons_masked() {
    let mut audit1 = lab(|_| ());
    put(&mut audit1, 0x94, b"Wang");
    let mut widths = sld(4);
    put(&mut widths, 0x558, &utf16("AliceSmith"));
    put(&mut widths, 0x94, b"Wang");
    let mut cjk_widths = sld(4);
    put(&mut cjk_widths, 0x558, &[0xD5, 0xC5, 0xC8, 0xFD]);
    put(&mut cjk_widths, 0x55C, &utf16("张三"));

    let run = lab(|_| ());
    let kept = vec![
        span(&run, &utf16("Flow.Nominal")),
        span(&run, b"Off\0"),
        span(&run, b"LEFTOVER_SLACK_BYTES"),
    ];
    let bare = lab(|r| (r.method, r.aux) = (None, None));
    let commented = method(|m| m.sii = SII_WITH_NOTES);
    let trailing_sld = [sld(2), utf16("by Alice Smith")].concat();
    let trailing_raw = [lab(|_| ()), utf16("by Alice Smith")].concat();
    let mut reserved = sld(2);
    reserved[0x120] = 0x41;
    let cases = [
        ("run.raw", kept, run),
        ("mini.raw", vec![], method(|m| m.mini = true)),
        ("embedded.raw", vec![span(&bare, &utf16("TSQ 9610"))], bare),
        ("audit1.raw", vec![(0x94, 0x98)], audit1),
        ("v2.sld", vec![span(&sld(2), &utf16("TBP-001"))], sld(2)),
        ("v4.sld", vec![], [sld(4), vec![0; 16]].concat()),
        ("widths.sld", vec![(0x558, 0x582), (0x94, 0x98)], widths),
        ("cjk_widths.sld", vec![(0x558, 0x560)], cjk_widths),
        (
            "notes.raw",
            vec![span(&commented, "<!-- by Alice Smith -->".as_bytes())],
            commented,
        ),
        (
            "trailing.sld",
            vec![span(&trailing_sld, &utf16("by Alice Smith"))],
            trailing_sld,
        ),
        (
            "trailing.raw",
            vec![span(&trailing_raw, &utf16("by Alice Smith"))],
            trailing_raw,
        ),
        ("reserved.sld", vec![(0x120, 0x121)], reserved),
    ];
    for (name, kept, data) in cases {
        let cleaned = clean_single(name, &data);
        assert_eq!(cleaned.len(), data.len(), "{name}");
        let reparsed = parse_document(&cleaned).expect(name);
        assert!(!format!("{reparsed:?}").contains('\u{5858}'), "{name}");
        let persons = written::read(written::Format::Thermo, name, &data).expect(name);
        assert!(!persons.is_empty(), "{name}");
        for v in persons {
            let at = v.at.expect("thermo fields are placed");
            let masked = &cleaned[at..at + v.value.len()];
            assert!(masked.iter().all(|&b| b == 0 || b == b'X'), "{name}");
        }
        for (start, end) in kept {
            assert_eq!(cleaned[start..end], data[start..end], "{name}");
        }
        assert_eq!(
            clean_single(name, &cleaned),
            cleaned,
            "{name} is idempotent"
        );
    }
}

#[test]
fn a_file_that_is_not_a_finnigan_run_or_sequence_is_refused() {
    let mut file_type = sld(2);
    put(&mut file_type, 0x22, &0x0099u16.to_le_bytes());
    let error = parse_document(&file_type).expect_err("file type");
    assert!(
        error
            .to_string()
            .contains("unsupported Finnigan file_type 0x0099"),
        "{error}"
    );
    assert!(
        matches!(error.kind(), Some(Kind::Unsupported(_))),
        "{error}"
    );
    let not_finnigan = utf16("by Alice Smith");
    assert!(written::clean(&[("main.sld", &sld(4)[..]), ("other.raw", &not_finnigan)]).is_err());
}
