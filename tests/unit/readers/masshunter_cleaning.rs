#![allow(clippy::unwrap_used)]

use sequency_instruments::masshunter::{FieldKind, parse_qual_result, parse_xml_file};
use sequency_instruments::written::{self, Role};

fn clean_via_real_cleaner(files: &[(&str, &[u8])], target_path: &str) -> Vec<u8> {
    let out = written::clean(files).unwrap();
    let shipped: Vec<written::measure::Shipped<'_>> = files
        .iter()
        .zip(&out)
        .map(|(&(path, data), cf)| written::measure::Shipped {
            lab: data,
            path,
            copy: cf.changed.as_deref(),
        })
        .collect();
    assert!(
        written::measure::changed(&shipped).unwrap().is_empty(),
        "measure::changed flagged {target_path}"
    );

    let after_bufs: Vec<(&str, Vec<u8>)> = files
        .iter()
        .zip(&out)
        .map(|(&(path, data), cf)| (path, cf.changed.clone().unwrap_or_else(|| data.to_vec())))
        .collect();
    let second_in: Vec<(&str, &[u8])> =
        after_bufs.iter().map(|(p, b)| (*p, b.as_slice())).collect();
    let second_out = written::clean(&second_in).unwrap();
    for (cf, (path, _)) in second_out.iter().zip(&after_bufs) {
        assert!(
            cf.changed.is_none(),
            "Cleaner was not idempotent on {path} (second pass changed bytes)"
        );
    }

    after_bufs
        .into_iter()
        .find(|(p, _)| *p == target_path)
        .unwrap()
        .1
}

fn clean_xml(path: &str, xml: &[u8]) -> Vec<u8> {
    if path.eq_ignore_ascii_case("run.d/AcqData/sample_info.xml") {
        clean_via_real_cleaner(&[(path, xml)], path)
    } else {
        clean_via_real_cleaner(
            &[
                ("run.d/AcqData/sample_info.xml", b"<SampleInfo/>"),
                (path, xml),
            ],
            path,
        )
    }
}

struct NrbfBuilder {
    buf: Vec<u8>,
}

impl NrbfBuilder {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn header(&mut self) -> &mut Self {
        self.buf.extend_from_slice(&[
            0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0,
        ]);
        self
    }

    fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }

    fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn lps(&mut self, s: &str) -> &mut Self {
        let mut n = s.len();
        loop {
            let mut b = (n & 0x7f) as u8;
            n >>= 7;
            if n != 0 {
                b |= 0x80;
            }
            self.buf.push(b);
            if n == 0 {
                break;
            }
        }
        self.buf.extend_from_slice(s.as_bytes());
        self
    }

    fn library(&mut self, id: i32, name: &str) -> &mut Self {
        self.u8(12).i32(id).lps(name)
    }

    fn string_record(&mut self, id: i32, s: &str) -> &mut Self {
        self.u8(6).i32(id).lps(s)
    }

    fn member_ref(&mut self, id: i32) -> &mut Self {
        self.u8(9).i32(id)
    }

    fn object_null(&mut self) -> &mut Self {
        self.u8(10)
    }

    fn array_single_string(&mut self, id: i32, items: &[Option<&str>], start_id: i32) -> &mut Self {
        self.u8(17).i32(id).i32(items.len() as i32);
        let mut next_id = start_id;
        for item in items {
            match item {
                Some(s) => {
                    self.string_record(next_id, s);
                    next_id += 1;
                }
                None => {
                    self.object_null();
                }
            }
        }
        self
    }

    fn array_single_primitive_f64(&mut self, id: i32, values: &[f64]) -> &mut Self {
        self.u8(15).i32(id).i32(values.len() as i32).u8(6);
        for v in values {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }
        self
    }

    fn message_end(&mut self) -> &mut Self {
        self.u8(11)
    }

    fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(bytes);
        self
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

const LIB_CORE_TYPES: &str =
    "CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null";
const LIB_CORE_DEFS: &str =
    "CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null";
const LIB_QUAL_DEFS: &str =
    "QualDefinitions, Version=10.0.10305.10, Culture=neutral, PublicKeyToken=null";

#[test]
fn xml_sample_info_masks_the_operator_and_keeps_other_fields_through_real_cleaner() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<SampleInfo>\n",
        "  <Field><Name>OperatorName</Name><Value>zhangsan</Value></Field>\n",
        "  <Field><Name>Sample Name</Name><Value>SYN-001</Value></Field>\n",
        "  <Field><Name>Data File</Name><Value>D:\\MassHunter\\Data\\zhangsan\\SYN-001.d</Value></Field>\n",
        "  <Field><Name>Method</Name><Value>D:\\MassHunter\\Methods\\LCMS.m</Value></Field>\n",
        "  <Field><Name>Comment</Name><Value>样品备注</Value></Field>\n",
        "  <Field><Name>Sample Type</Name><Value>Sample</Value></Field>\n",
        "  <Field><Name>AcqTime</Name><Value>2026-11-12T14:00:00Z</Value></Field>\n",
        "  <Field><Name>Sample Position</Name><Value>P1-A1</Value></Field>\n",
        "</SampleInfo>\n",
    );
    let cleaned = clean_xml("run.d/AcqData/sample_info.xml", xml.as_bytes());
    assert_eq!(
        cleaned,
        xml.replacen("<Value>zhangsan</Value>", "<Value>XXXXXXXX</Value>", 1)
            .into_bytes()
    );
}

#[test]
fn xml_keeps_method_values_that_are_not_person_fields() {
    let pump = concat!(
        "<PumpMethod><Flow>0.5</Flow><SolventComposition><SolventElement>",
        "<Channel1UserName>Water + 0.1% HCOOH</Channel1UserName>",
        "<Channel2UserName>乙腈</Channel2UserName>",
        "</SolventElement></SolventComposition></PumpMethod>",
    );
    assert_eq!(
        clean_xml("run.d/AcqData/m.m/BinPump_1.xml", pump.as_bytes()),
        pump.as_bytes()
    );

    let method = concat!(
        "<Method><QualDAmethodPSetGroup><ParameterSet displayName=\"MFE 结果选项\"><Parameters>",
        "<Parameter id=\"MethodPath\"><DisplayName>Qualitative Method :</DisplayName>",
        "<Value>D:\\Methods\\user\\qual.m</Value></Parameter>",
        "<Parameter id=\"ChargeState\"><DisplayName>最大电荷态</DisplayName>",
        "<Value>>3</Value></Parameter>",
        "<Parameter id=\"ChargeState\"><DisplayName>最大电荷态</DisplayName>",
        "<Value>未知</Value></Parameter>",
        "<Parameter id=\"AreaReject\"><DisplayName>Area reject:</DisplayName>",
        "<Value>1000</Value></Parameter>",
        "<Parameter><DisplayName>False discovery rate threshold</DisplayName>",
        "<Value>1.0</Value></Parameter>",
        "</Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
    );
    assert_eq!(
        clean_xml("run.d/Results/qualitative.xml", method.as_bytes()),
        method.as_bytes()
    );
}

#[test]
fn xml_masks_the_located_person_fields_whatever_else_the_file_holds() {
    let operator = parse_xml_file(
        concat!(
            "\u{feff}<?custom target?><!-- any comment --><SampleInfo extra=\"1\" xmlns:p=\"urn:x\">",
            "<Field><Name> OperatorName </Name><Value>\n  zhang &amp; li  \n</Value></Field>",
            "<Field><Name>MysteryField</Name><Value>wang</Value></Field>",
            "<UnknownChild>1</UnknownChild></SampleInfo>",
        )
        .as_bytes(),
    )
    .unwrap();
    let configured = "<InstrConfig><instrumentInfo><ConfiguredBy>lisi</ConfiguredBy></instrumentInfo></InstrConfig>";
    let spans = |xml: &str| {
        parse_xml_file(xml.as_bytes())
            .unwrap()
            .mask_spans
            .iter()
            .map(|m| xml[m.start..m.end].to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(operator.mask_spans.len(), 1);
    assert_eq!(spans(configured), ["lisi"]);
    assert!(spans("<Method><ConfiguredBy>lisi</ConfiguredBy></Method>").is_empty());
    assert!(
        spans("<SampleInfo><Field><Name>OperatorName</Name><Value> </Value></Field></SampleInfo>")
            .is_empty()
    );
    assert!(parse_xml_file(b"<SampleInfo>").is_err());
}

#[test]
fn qual_result_masks_its_user_name_and_keeps_paths_vendor_and_numeric_bytes_through_real_cleaner() {
    let mut b = NrbfBuilder::new();
    b.header();
    b.library(2, LIB_CORE_TYPES)
        .library(3, LIB_CORE_DEFS)
        .library(4, LIB_QUAL_DEFS);

    b.u8(16).i32(1).i32(9);

    b.u8(5)
        .i32(10)
        .lps("Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory")
        .i32(1)
        .lps("m_userName")
        .u8(1)
        .i32(2);
    b.member_ref(500);

    b.u8(5)
        .i32(20)
        .lps("Agilent.MassSpectrometry.DataAnalysis.AcqDataSource")
        .i32(2)
        .lps("DataSource+m_sourcePath")
        .lps("m_deviceName")
        .u8(1)
        .u8(1)
        .i32(4);
    b.string_record(21, "D:\\Data\\zhangsan\\run01.d");
    b.string_record(22, "QTOF");

    b.u8(5)
        .i32(30)
        .lps("Agilent.MassSpectrometry.DataAnalysis.StringParameter")
        .i32(3)
        .lps("Parameter+m_displayName")
        .lps("Parameter+m_usageKey")
        .lps("m_value")
        .u8(1)
        .u8(1)
        .u8(1)
        .i32(2);
    b.string_record(31, "显示名称");
    b.string_record(32, "CefPath");
    b.string_record(33, "D:\\Cef\\SynthTag-42.cef");

    b.u8(5)
        .i32(40)
        .lps("Agilent.MassSpectrometry.DataAnalysis.StringCollectionParameter")
        .i32(3)
        .lps("Parameter+m_displayName")
        .lps("Parameter+m_usageKey")
        .lps("m_value")
        .u8(1)
        .u8(1)
        .u8(2)
        .i32(2);
    b.string_record(41, "File Paths");
    b.string_record(48, "LibraryPaths");
    b.u8(5)
        .i32(42)
        .lps("Agilent.MassSpectrometry.DataAnalysis.CoreList`1[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]")
        .i32(1)
        .lps("CoreList<T>+m_list")
        .u8(2)
        .i32(2);
    b.u8(4)
        .i32(43)
        .lps("System.Collections.Generic.List`1[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]")
        .i32(1)
        .lps("_items")
        .u8(2);
    b.array_single_string(44, &[Some("C:\\Lab\\secret.cef"), None], 45);

    b.u8(5)
        .i32(50)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary")
        .i32(6)
        .lps("ResultAttributeValueDictionaryKey0")
        .lps("ResultAttributeValueDictionaryValue0")
        .lps("ResultAttributeValueDictionaryKey1")
        .lps("ResultAttributeValueDictionaryValue1")
        .lps("ResultAttributeValueDictionaryKey2")
        .lps("ResultAttributeValueDictionaryValue2")
        .u8(2)
        .u8(1)
        .u8(2)
        .u8(1)
        .u8(2)
        .u8(1)
        .i32(2);
    b.u8(5)
        .i32(51)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ResultAttribute")
        .i32(1)
        .lps("value__")
        .u8(0)
        .u8(8)
        .i32(3)
        .i32(23);
    b.string_record(52, "SYN-001.d");
    b.u8(1).i32(53).i32(51).i32(2);
    b.string_record(54, "FindByFormula");
    b.u8(1).i32(55).i32(51).i32(138);
    b.string_record(56, "12.345");

    b.u8(5)
        .i32(60)
        .lps("Agilent.MassSpectrometry.DataAnalysis.Qualitative.DataItem")
        .i32(2)
        .lps("m_xmlAttrKeyValueKey")
        .lps("m_xmlAttrKeyValueValue")
        .u8(2)
        .u8(2)
        .i32(4);
    b.array_single_string(
        61,
        &[Some("DI_ATTR_ANALYSIS_PATH"), Some("DI_ATTR_TYPE")],
        62,
    );
    b.array_single_string(
        64,
        &[Some("D:\\Lab\\zhangsan\\a.d"), Some("Chromatogram")],
        65,
    );

    b.u8(4)
        .i32(70)
        .lps("System.Collections.Generic.KeyValuePair`2[[Agilent.MassSpectrometry.DataAnalysis.DataView, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null],[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]")
        .i32(2)
        .lps("key")
        .lps("value")
        .u8(2)
        .u8(1);
    b.object_null();
    b.string_record(71, "SYN-001.d");

    b.u8(4)
        .i32(80)
        .lps("System.Collections.Generic.KeyValuePair`2[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089],[Agilent.MassSpectrometry.DataAnalysis.IParameter, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]")
        .i32(2)
        .lps("key")
        .lps("value")
        .u8(1)
        .u8(2);
    b.string_record(500, "zhangsan");
    b.object_null();

    let spectrum = [101.25_f64, 250.5_f64, 399.75_f64];
    b.array_single_primitive_f64(90, &spectrum);

    b.message_end();

    let data = b.finish();
    let parsed = parse_qual_result(&data).unwrap();
    assert!(
        parsed.spans.iter().any(|s| {
            s.kind == FieldKind::NumericArray && (s.end - s.start) == spectrum.len() * 8
        })
    );
    assert!(
        parsed
            .mask_spans
            .iter()
            .any(|m| &data[m.start..m.end] == b"zhangsan")
    );

    let sample_info =
        b"<SampleInfo><Field><Name>OperatorName</Name><Value>zhangsan</Value></Field></SampleInfo>";
    let qual_path = "run.d/Results/Qual/Version2/QualResult.bin";
    let cleaned = clean_via_real_cleaner(
        &[
            ("run.d/AcqData/sample_info.xml", sample_info.as_slice()),
            (qual_path, data.as_slice()),
        ],
        qual_path,
    );
    assert_eq!(cleaned.len(), data.len());

    for m in &parsed.mask_spans {
        assert!(
            cleaned[m.start..m.end].iter().all(|&b| b == b'X'),
            "person field survived real cleaner: {:?}",
            String::from_utf8_lossy(&data[m.start..m.end])
        );
    }

    let spec_bytes: Vec<u8> = spectrum.iter().flat_map(|v| v.to_le_bytes()).collect();
    for kept in [
        &b"D:\\Data\\zhangsan\\run01.d"[..],
        &b"SYN-001.d"[..],
        &b"QTOF"[..],
        &b"FindByFormula"[..],
        &b"12.345"[..],
        &b"DI_ATTR_TYPE"[..],
        &b"Chromatogram"[..],
        spec_bytes.as_slice(),
    ] {
        assert!(
            cleaned.windows(kept.len()).any(|w| w == kept),
            "expected vendor/numeric bytes to be preserved: {:?}",
            String::from_utf8_lossy(kept)
        );
    }
}

#[test]
fn qual_result_masks_a_person_string_shared_by_reference_and_keeps_its_slack() {
    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, "AnyLibrary")
        .u8(5)
        .i32(10)
        .lps("Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory")
        .i32(2)
        .lps("m_operator")
        .lps("m_note")
        .u8(1)
        .u8(1)
        .i32(2);
    b.string_record(11, "zhangsan").member_ref(11);
    b.u8(1).i32(12).i32(10);
    b.member_ref(11).string_record(13, "kept");
    b.message_end().raw(b"tail");
    let data = b.finish();
    let parsed = parse_qual_result(&data).unwrap();
    let masked: Vec<&[u8]> = parsed
        .mask_spans
        .iter()
        .map(|m| &data[m.start..m.end])
        .collect();
    assert_eq!(masked, [b"zhangsan".as_slice()]);
}

#[test]
fn registry_marks_cd_and_stg_parsed_and_cg_and_mspeak_signal() {
    let fmt = written::Format::MassHunter;
    assert_eq!(fmt.role("r.d/acqdata/test.m/191_1.stg"), Some(Role::Parsed));
    assert_eq!(fmt.role("r.d/acqdata/vwd1.cd"), Some(Role::Parsed));
    assert_eq!(fmt.role("r.d/acqdata/vwd1.cg"), Some(Role::Signal));
    assert_eq!(fmt.role("r.d/acqdata/mspeak.bin"), Some(Role::Signal));
}
