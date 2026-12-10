#![allow(clippy::unwrap_used)]

use sequency_instruments::masshunter::{FieldKind, parse_qual_result, parse_xml_file};
use sequency_instruments::written;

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
    for (cf, (path, before)) in second_out.iter().zip(&after_bufs) {
        assert!(
            cf.changed.is_none(),
            "Cleaner was not idempotent on {path} (second pass changed bytes)"
        );
        let _ = before;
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
        let mut out = Vec::new();
        for _ in 1..QUAL_RESULT_STREAMS {
            out.extend_from_slice(&EMPTY_STREAM);
        }
        out.extend_from_slice(&self.buf);
        out
    }
}

const QUAL_RESULT_STREAMS: usize = 11;
const EMPTY_STREAM: [u8; 18] = [
    0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0, 11,
];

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
    let parsed = parse_xml_file(xml.as_bytes()).unwrap();
    parsed.verify_full_coverage().unwrap();
    assert!(
        parsed
            .mask_spans
            .iter()
            .any(|m| m.personal && &xml.as_bytes()[m.start..m.end] == b"zhangsan")
    );

    let cleaned = clean_xml("run.d/AcqData/sample_info.xml", xml.as_bytes());
    assert_eq!(cleaned.len(), xml.len());
    let text = std::str::from_utf8(&cleaned).unwrap();

    assert!(!text.contains("<Value>zhangsan</Value>"));
    assert!(text.contains("<Value>SYN-001</Value>"));
    assert!(text.contains("<Name>Comment</Name><Value>\u{6837}\u{54c1}\u{5907}\u{6ce8}</Value>"));

    assert!(text.contains("<Name>Sample Type</Name><Value>Sample</Value>"));
    assert!(text.contains("<Name>AcqTime</Name><Value>2026-11-12T14:00:00Z</Value>"));
    assert!(text.contains("<Name>Sample Position</Name><Value>P1-A1</Value>"));
}

#[test]
fn xml_pump_method_and_qual_method_keyed_parameters() {
    let pump = concat!(
        "<PumpMethod><Flow>0.5</Flow><SolventComposition><SolventElement>",
        "<Channel1UserName>Water + 0.1% HCOOH</Channel1UserName>",
        "<Channel2UserName>乙腈</Channel2UserName>",
        "</SolventElement></SolventComposition></PumpMethod>",
    );
    parse_xml_file(pump.as_bytes()).unwrap();
    let cleaned_p = clean_xml("run.d/AcqData/m.m/BinPump_1.xml", pump.as_bytes());
    let text_p = std::str::from_utf8(&cleaned_p).unwrap();
    assert!(text_p.contains("<Flow>0.5</Flow>"));
    assert!(text_p.contains("<Channel1UserName>Water + 0.1% HCOOH</Channel1UserName>"));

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
    parse_xml_file(method.as_bytes()).unwrap();
    let cleaned_m = clean_xml("run.d/Results/qualitative.xml", method.as_bytes());
    let text_m = std::str::from_utf8(&cleaned_m).unwrap();
    assert!(text_m.contains("<DisplayName>最大电荷态</DisplayName>"));
    assert!(text_m.contains("<DisplayName>Qualitative Method :</DisplayName>"));
    assert!(text_m.contains("<DisplayName>Area reject:</DisplayName><Value>1000</Value>"));
    assert!(
        text_m.contains(
            "<DisplayName>False discovery rate threshold</DisplayName><Value>1.0</Value>"
        )
    );
}

#[test]
fn xml_fails_closed_on_unknown_structure_and_empty_keys() {
    let cases = [
        ("unknown root", "<UnknownRoot><A>1</A></UnknownRoot>"),
        (
            "unknown child",
            "<SampleInfo><UnknownChild>1</UnknownChild></SampleInfo>",
        ),
        ("unknown attribute", "<SampleInfo extra=\"1\"/>"),
        (
            "unknown comment",
            "<!-- not a known vendor template comment --><SampleInfo/>",
        ),
        (
            "unknown processing instruction",
            "<?custom target?><SampleInfo/>",
        ),
        (
            "unknown SampleInfo field name",
            "<SampleInfo><Field><Name>MysteryField</Name><Value>abc</Value></Field></SampleInfo>",
        ),
        (
            "unknown SampleInfo field name with empty value",
            "<SampleInfo><Field><Name>MysteryField</Name><Value/></Field></SampleInfo>",
        ),
        (
            "duplicate Name inside SampleInfo Field",
            "<SampleInfo><Field><Name>Sample Type</Name><Name>zhangsan</Name><Value>Sample</Value></Field></SampleInfo>",
        ),
        (
            "unknown Method parameter id",
            "<Method><Parameter id=\"NotInClosedTable\"><Value>1</Value></Parameter></Method>",
        ),
        (
            "id-less Method parameter with empty value",
            "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters><Parameter><DisplayName>Other</DisplayName><Value/></Parameter></Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
        ),
        (
            "unknown NewDataSet SectionInfo ID",
            "<NewDataSet><SectionInfo><ID>UnknownKey</ID><Value>zhangsan</Value></SectionInfo></NewDataSet>",
        ),
        (
            "unknown DeviceConfigInformation Parameter ResourceID",
            "<DeviceConfigInformation><Parameter><ResourceID>UnknownRes</ResourceID><Value>zhangsan</Value></Parameter></DeviceConfigInformation>",
        ),
        (
            "unknown XML namespace declaration with probe",
            "<SampleInfo xmlns:p=\"urn:zhangsan\"/>",
        ),
        (
            "unknown default XML namespace declaration with probe",
            "<SampleInfo xmlns=\"urn:zhangsan\"/>",
        ),
        (
            "prefixed XML element tag",
            "<SampleInfo xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><xsi:Field/></SampleInfo>",
        ),
        (
            "UNC path inside AutomationInfo ProgramPath",
            "<AutomationInfo><ProgramExecutions><ProgramExecution><ProgramPath>\\\\server\\share\\zhangsan\\run.exe</ProgramPath></ProgramExecution></ProgramExecutions></AutomationInfo>",
        ),
    ];
    for (label, xml) in cases {
        assert!(
            parse_xml_file(xml.as_bytes()).is_err(),
            "expected refusal for {label}: {xml}"
        );
    }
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
    parsed.verify_full_coverage().unwrap();
    assert!(
        parsed.spans.iter().any(|s| {
            s.kind == FieldKind::NumericArray && (s.end - s.start) == spectrum.len() * 8
        })
    );
    assert!(
        parsed
            .mask_spans
            .iter()
            .any(|m| m.personal && &data[m.start..m.end] == b"zhangsan")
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

    for m in parsed.mask_spans.iter().filter(|m| m.personal) {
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
fn qual_result_refuses_text_hidden_in_boolean_values() {
    let boolean_array = |values: &[u8]| {
        let mut b = NrbfBuilder::new();
        b.header()
            .u8(15)
            .i32(1)
            .i32(values.len() as i32)
            .u8(1)
            .raw(values)
            .message_end();
        b.finish()
    };
    assert!(parse_qual_result(&boolean_array(&[0, 1, 1, 0])).is_ok());
    assert!(parse_qual_result(&boolean_array(b"zhangsan")).is_err());
}

#[test]
fn qual_result_fails_closed_on_unknown_keys_empty_values_and_name_probes() {
    let mut b = NrbfBuilder::new();
    b.header()
        .library(
            2,
            "CoreTypes, Version=11.0.0.0, Culture=neutral, PublicKeyToken=null",
        )
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Vendor.UnknownNamespace")
        .i32(0)
        .i32(2)
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.UnknownClass")
        .i32(1)
        .lps("m_secret")
        .u8(1)
        .i32(2)
        .string_record(3, "value")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .library(3, LIB_CORE_DEFS)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary")
        .i32(2)
        .lps("ResultAttributeValueDictionaryKey0")
        .lps("ResultAttributeValueDictionaryValue0")
        .u8(2)
        .u8(1)
        .i32(2)
        .u8(5)
        .i32(10)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ResultAttribute")
        .i32(1)
        .lps("value__")
        .u8(0)
        .u8(8)
        .i32(3)
        .i32(999)
        .string_record(12, "mystery")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .library(3, LIB_CORE_DEFS)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary")
        .i32(2)
        .lps("ResultAttributeValueDictionaryKey0")
        .lps("ResultAttributeValueDictionaryValue0")
        .u8(2)
        .u8(1)
        .i32(2)
        .u8(5)
        .i32(10)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ResultAttribute")
        .i32(1)
        .lps("value__")
        .u8(0)
        .u8(8)
        .i32(3)
        .i32(2)
        .string_record(12, "zhangsan")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(4, LIB_QUAL_DEFS)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.Qualitative.DataItem")
        .i32(2)
        .lps("m_xmlAttrKeyValueKey")
        .lps("m_xmlAttrKeyValueValue")
        .u8(2)
        .u8(2)
        .i32(4)
        .array_single_string(10, &[Some("DI_ATTR_MYSTERY")], 11)
        .array_single_string(12, &[None], 13)
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(4, LIB_QUAL_DEFS)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.Qualitative.DataItem")
        .i32(2)
        .lps("m_xmlAttrKeyValueKey")
        .lps("m_xmlAttrKeyValueValue")
        .u8(2)
        .u8(2)
        .i32(4)
        .array_single_string(10, &[Some("DI_ATTR_TYPE")], 11)
        .array_single_string(12, &[Some("zhangsan")], 13)
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.StringParameter")
        .i32(2)
        .lps("Parameter+m_usageKey")
        .lps("m_value")
        .u8(1)
        .u8(1)
        .i32(2)
        .string_record(10, "UnknownUsageKey")
        .string_record(11, "")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.StringCollectionParameter")
        .i32(2)
        .lps("Parameter+m_usageKey")
        .lps("m_value")
        .u8(1)
        .u8(2)
        .i32(2)
        .string_record(10, "UnknownCollectionKey")
        .object_null()
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .string_record(1, "unowned top-level string")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header().library(2, LIB_CORE_TYPES);
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.Anything")
        .i32(0)
        .i32(2)
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(15)
        .i32(1)
        .i32(2)
        .u8(3)
        .raw(b"ab")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(15)
        .i32(1)
        .i32(8)
        .u8(2)
        .raw(b"zhangsan")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.UnitDictionary")
        .i32(1)
        .lps("data")
        .u8(7)
        .u8(2)
        .i32(2)
        .u8(15)
        .i32(10)
        .i32(8)
        .u8(2)
        .raw(b"zhangsan")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.AlgorithmInfo")
        .i32(1)
        .lps("m_Author")
        .u8(1)
        .i32(2)
        .string_record(10, "zhangsan")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(4, LIB_QUAL_DEFS)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.AcqDataSource")
        .i32(1)
        .lps("m_deviceName")
        .u8(1)
        .i32(4)
        .string_record(10, "zhangsan")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .u8(4)
        .i32(1)
        .lps("System.Collections.Generic.KeyValuePair`2[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089],[System.Int32, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]")
        .i32(2)
        .lps("key")
        .lps("value")
        .u8(1)
        .u8(0)
        .u8(8)
        .string_record(10, "zhangsan")
        .i32(1)
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());

    let mut b = NrbfBuilder::new();
    b.header()
        .library(2, LIB_CORE_TYPES)
        .u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.BoolParameter")
        .i32(1)
        .lps("Parameter+m_usageKey")
        .u8(1)
        .i32(2)
        .string_record(10, "zhangsan")
        .message_end();
    assert!(parse_qual_result(&b.finish()).is_err());
}

fn qual_result_with_int_member(class: &str, member: &str) -> Vec<u8> {
    let mut b = NrbfBuilder::new();
    b.header().library(2, LIB_CORE_TYPES);
    b.u8(5)
        .i32(1)
        .lps(class)
        .i32(1)
        .lps(member)
        .u8(0)
        .u8(8)
        .i32(2)
        .i32(7)
        .message_end();
    b.finish()
}

#[test]
fn qual_result_reads_peak_list_annotation_and_integrator_class_layouts() {
    for (class, member) in [
        (
            "Agilent.MassSpectrometry.DataAnalysis.MsPeakList`1[[Agilent.MassSpectrometry.DataAnalysis.MsPeak, CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
            "PeakListBase+m_lastId",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.ChromPeakList`1[[Agilent.MassSpectrometry.DataAnalysis.MsChromPeak, CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
            "ChromPeakList+m_lastError",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.MsChromPeak",
            "ChromPeak+m_startFlags",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.MsPeak",
            "PeakBase+m_version",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.TextAnnotation",
            "GenericAnnotation+m_id",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.AnchoredProperties",
            "m_lineWeight",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.PSetRTEIntegrator",
            "ParameterSet+m_version",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.TangentSkimModeType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
            "m_value",
        ),
        (
            "Agilent.MassSpectrometry.DataAnalysis.IntegrationEventType",
            "value__",
        ),
    ] {
        parse_qual_result(&qual_result_with_int_member(class, member))
            .unwrap_or_else(|e| panic!("{class} {member}: {e}"));
        let err = parse_qual_result(&qual_result_with_int_member(class, "m_operator"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown member"), "{class}: {err}");
    }
}

fn qual_result_with_member_type(binary: u8, type_name: &str) -> Vec<u8> {
    let mut b = NrbfBuilder::new();
    b.header().library(4, LIB_QUAL_DEFS);
    b.u8(5)
        .i32(1)
        .lps("Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory")
        .i32(1)
        .lps("m_userName")
        .u8(binary)
        .lps(type_name);
    if binary == 4 {
        b.i32(4);
    }
    b.i32(4).object_null().message_end();
    b.finish()
}

#[test]
fn qual_result_refuses_a_member_type_name_outside_its_closed_tables() {
    for (binary, known) in [
        (3, "System.Collections.ArrayList"),
        (
            3,
            "System.Collections.Generic.List`1[[Agilent.MassSpectrometry.DataAnalysis.PSetIntegrationEvent, CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
        ),
        (
            4,
            "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory",
        ),
        (
            4,
            "Agilent.MassSpectrometry.DataAnalysis.PSetIntegrationEvent",
        ),
        (
            4,
            "Agilent.MassSpectrometry.DataAnalysis.BaselineCorrectionType[]",
        ),
        (4, "System.Drawing.Font"),
    ] {
        parse_qual_result(&qual_result_with_member_type(binary, known))
            .unwrap_or_else(|e| panic!("type {binary} {known}: {e}"));
        for probe in ["Li Si", "System.Collections.ArrayList Li Si"] {
            assert!(
                parse_qual_result(&qual_result_with_member_type(binary, probe)).is_err(),
                "type {binary} {probe}"
            );
        }
    }
    assert!(
        parse_qual_result(&qual_result_with_member_type(
            3,
            "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory"
        ))
        .is_err()
    );
}

#[test]
fn xml_refuses_doctype_cdata_and_character_references_in_vendor_labels() {
    let info = |body: &str| {
        format!(
            "<SampleInfo><Field><Name>Sample Type</Name><Value>{body}</Value></Field></SampleInfo>"
        )
    };
    parse_xml_file(info("Sample").as_bytes()).unwrap();
    parse_xml_file(
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>{}",
            info("Sample")
        )
        .as_bytes(),
    )
    .unwrap();
    for refused in [
        format!(
            "<!DOCTYPE SampleInfo [<!ENTITY n \"zhangsan\">]>{}",
            info("Sample")
        ),
        format!("<!DOCTYPE SampleInfo>{}", info("Sample")),
        info("<![CDATA[Sample]]>"),
        format!("<?xml version=\"1.1\"?>{}", info("Sample")),
        format!(
            "<?xml version=\"1.0\" encoding=\"GB2312\"?>{}",
            info("Sample")
        ),
    ] {
        assert!(
            parse_xml_file(refused.as_bytes()).is_err(),
            "expected refusal: {refused}"
        );
    }

    let method = |label: &str| {
        format!(
            "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters>\
             <Parameter id=\"ChargeState\"><DisplayName>{label}</DisplayName><Value>3</Value></Parameter>\
             </Parameters></ParameterSet></QualDAmethodPSetGroup></Method>"
        )
    };
    parse_xml_file(method("最大电荷态").as_bytes()).unwrap();
    for refused in [
        method("&#26368;大电荷态"),
        method("&#x6700;大电荷态"),
        method("&#77;ax charge"),
    ] {
        let err = parse_xml_file(refused.as_bytes()).unwrap_err().to_string();
        assert!(err.contains("character reference"), "{err}");
    }
}

#[test]
fn qual_result_holds_exactly_eleven_streams() {
    let streams = |n: usize| EMPTY_STREAM.repeat(n);
    assert!(parse_qual_result(&streams(QUAL_RESULT_STREAMS)).is_ok());
    for n in [1, QUAL_RESULT_STREAMS - 1, QUAL_RESULT_STREAMS + 1] {
        let err = parse_qual_result(&streams(n)).unwrap_err().to_string();
        assert!(err.contains("expected 11"), "{n}: {err}");
    }
}
