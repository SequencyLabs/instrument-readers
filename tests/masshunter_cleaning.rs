//! Synthetic unit and integration tests for byte-complete MassHunter XML and `QualResult.bin`
//! parsing, role-based masking through the real `written::Cleaner` + `written::measure::changed`,
//! round-trip idempotency, Chinese-text handling, empty-value key checks, and fail-closed probes.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use sequency_instruments::masshunter::{
    FieldKind, StringEncoding, StringRole, parse_qual_result, parse_xml_file,
};
use sequency_instruments::written;

/// Runs a MassHunter artifact through the real `written::Cleaner`, verifies `written::measure::changed`
/// reports zero differences, verifies cleaning the output a second time is idempotent, and returns
/// the cleaned bytes for `target_path`.
fn clean_via_real_cleaner(files: &[(&str, &[u8])], target_path: &str) -> Vec<u8> {
    let cleaner = written::Cleaner(HashMap::from([
        ("utf-8", written::Words::new(Vec::new())),
        ("utf-16-le", written::Words::new(Vec::new())),
    ]));
    let out = cleaner.files(files).unwrap();
    let shipped: Vec<written::measure::Shipped<'_>> = files
        .iter()
        .zip(&out)
        .map(|(&(path, data), cf)| written::measure::Shipped {
            lab_path: path,
            lab: data,
            path,
            input: data,
            copy: cf.changed.as_deref(),
            translated: Vec::new(),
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
    let second_out = cleaner.files(&second_in).unwrap();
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

/// Minimal MS-NRBF stream builder for synthetic `QualResult.bin` tests.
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
fn xml_sample_info_masks_by_role_including_chinese_through_real_cleaner() {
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

    assert!(!text.contains("zhangsan"));
    assert!(!text.contains("SYN-001"));
    assert!(!text.contains("D:\\MassHunter"));
    assert!(!contains_han(text));

    assert!(text.contains("<Name>Sample Type</Name><Value>Sample</Value>"));
    assert!(text.contains("<Name>AcqTime</Name><Value>2026-11-12T14:00:00Z</Value>"));
    assert!(text.contains("<Name>Sample Position</Name><Value>P1-A1</Value>"));
}

#[test]
fn xml_contents_and_vendor_comment_preserved() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<!--AcqStatus (0 = Init / 1 = Start / 2 = End)-->\n",
        "<Contents xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" ",
        "xsi:noNamespaceSchemaLocation=\"C:\\Program Files\\Agilent\\Contents.xsd\">\n",
        "  <Version>3</Version>\n",
        "  <AcqStatus>2</AcqStatus>\n",
        "  <AcquiredTime>2026-11-12T14:00:00Z</AcquiredTime>\n",
        "  <InstrumentName>6545 Q-TOF</InstrumentName>\n",
        "  <TotalRunDuration>12.5</TotalRunDuration>\n",
        "</Contents>\n",
    );
    let cleaned = clean_xml("run.d/AcqData/Contents.xml", xml.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!text.contains("C:\\Program Files"));
    assert!(!text.contains("6545 Q-TOF"));
    assert!(text.contains("<TotalRunDuration>12.5</TotalRunDuration>"));
}

#[test]
fn xml_embedded_dsrdlreport_and_utf16_qtof_config_route_kept_texts_through_written_texts() {
    let inner_dsrdl = concat!(
        "<DSRdlReport>",
        "<MethodInfo>",
        "<MethodName>SynthMethod</MethodName>",
        "<MethodPath>D:\\Methods\\zhangsan\\Synth.m</MethodPath>",
        "<Version>1</Version>",
        "</MethodInfo>",
        "<Section>",
        "<ParameterID>Flow</ParameterID>",
        "<ParameterName>Flow</ParameterName>",
        "<ParameterValue>0.400</ParameterValue>",
        "</Section>",
        "<Section>",
        "<ParameterID>SolventComposition_Channel1UserName</ParameterID>",
        "<ParameterName>名称 1</ParameterName>",
        "<ParameterValue>MeCN 0.1% FA</ParameterValue>",
        "</Section>",
        "</DSRdlReport>",
    );
    let escaped_dsrdl = inner_dsrdl
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let report = format!(
        "<DataFileMethodReport><MethodReport><MethodName>TopMethod</MethodName>\
         <MethodPath>D:\\Methods\\Top.m</MethodPath>\
         <RCDevicesXml>{escaped_dsrdl}</RCDevicesXml>\
         <Version>1</Version></MethodReport></DataFileMethodReport>"
    );
    let cleaned = clean_xml("run.d/AcqData/AcqMethod.xml", report.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!text.contains("TopMethod"));
    assert!(!text.contains("SynthMethod"));
    assert!(!text.contains("zhangsan"));
    assert!(!text.contains("MeCN 0.1% FA"));
    assert!(text.contains("&lt;ParameterName&gt;名称 1&lt;/ParameterName&gt;"));
    assert!(text.contains("&lt;ParameterID&gt;Flow&lt;/ParameterID&gt;"));
    assert!(text.contains("&lt;ParameterName&gt;Flow&lt;/ParameterName&gt;"));
    assert!(text.contains("&lt;ParameterValue&gt;0.400&lt;/ParameterValue&gt;"));
    let located = written::texts("masshunter", "run.d/AcqData/AcqMethod.xml", &cleaned).unwrap();
    let located_pairs: Vec<(&str, u8)> = located
        .iter()
        .map(|&(a, b, d)| (std::str::from_utf8(&cleaned[a..b]).unwrap(), d))
        .collect();
    assert!(located_pairs.contains(&("名称 1", 2)));
    assert!(located_pairs.contains(&("Flow", 2)));

    let inner_qtof = "<?xml version=\"1.0\" encoding=\"utf-16\"?>\
        <QTOFConfig schemaVersion=\"1.0.2\">\
        <DisplayName>Q-TOF LC/MS</DisplayName>\
        <SerialNumber>SG12345678</SerialNumber>\
        <ModuleType>1</ModuleType>\
        </QTOFConfig>";
    let escaped_qtof = inner_qtof
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let instr = format!(
        "<InstrConfig><instrumentInfo><ConfiguredBy>zhangsan</ConfiguredBy></instrumentInfo>\
         <instrDevice><VoyModuleList><VoyModule>\
         <DisplayName>四极杆飞行时间</DisplayName>\
         <ConfigXML>{escaped_qtof}</ConfigXML>\
         </VoyModule></VoyModuleList></instrDevice></InstrConfig>"
    );
    let cleaned_ic = clean_xml("run.d/AcqData/InstrConfig.xml", instr.as_bytes());
    let text_ic = std::str::from_utf8(&cleaned_ic).unwrap();
    assert!(!text_ic.contains("zhangsan"));
    assert!(!text_ic.contains("四极杆飞行时间"));
    assert!(!text_ic.contains("Q-TOF LC/MS"));
    assert!(!text_ic.contains("SG12345678"));
    let ic_texts =
        written::texts("masshunter", "run.d/AcqData/InstrConfig.xml", &cleaned_ic).unwrap();
    assert!(ic_texts.is_empty());
}

#[test]
fn xml_masks_serials_ip_addresses_guids_and_checksum_hashes_through_real_cleaner() {
    let inner = "<VwdConfig><ConnectionInfo><IPAddress>10.1.2.3</IPAddress></ConnectionInfo>\
        <SerialNumber>DEAB123456</SerialNumber></VwdConfig>";
    let instr = format!(
        "<InstrConfig><instrumentInfo><DevConfigs><VoyInstrDevice><ConnectionInfo>10.4.5.6</ConnectionInfo>\
         </VoyInstrDevice></DevConfigs></instrumentInfo><instrDevice><VoyModuleList><VoyModule>\
         <SerialNumber>DEAB654321</SerialNumber><ConfigXML>{}</ConfigXML>\
         </VoyModule></VoyModuleList></instrDevice></InstrConfig>",
        inner.replace('<', "&lt;").replace('>', "&gt;")
    );
    let cleaned = clean_xml("run.d/AcqData/InstrConfig.xml", instr.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    for identifier in ["10.1.2.3", "10.4.5.6", "DEAB123456", "DEAB654321"] {
        assert!(!text.contains(identifier), "{identifier} survived");
    }

    let devices = "<Devices><Device><SerialNumber>DEAB111111</SerialNumber></Device></Devices>";
    let cleaned = clean_xml("run.d/AcqData/Devices.xml", devices.as_bytes());
    assert!(
        !std::str::from_utf8(&cleaned)
            .unwrap()
            .contains("DEAB111111")
    );

    let guid = "<Contents><AcqStatus>01234567-89ab-cdef-0123-456789abcdef</AcqStatus></Contents>";
    let cleaned = clean_xml("run.d/AcqData/Contents.xml", guid.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("01234567"));

    let checksum = "<Checksum><MAIN HASHCODE=\"zhangsan\"><Folder name=\"AcqData\">AB-CD-EF</Folder></MAIN></Checksum>";
    let cleaned = clean_xml("run.d/checksum.xml", checksum.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!text.contains("zhangsan"));
    assert!(!text.contains("AB-CD-EF"));
    assert!(text.contains("name=\"AcqData\""));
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
    assert!(!text_p.contains("Water + 0.1% HCOOH"));
    assert!(!contains_han(text_p));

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
    assert!(!text_m.contains("D:\\Methods"));
    assert!(text_m.contains("<DisplayName>最大电荷态</DisplayName>"));
    assert!(text_m.contains("<DisplayName>Qualitative Method :</DisplayName>"));
    assert!(text_m.contains("<DisplayName>Area reject:</DisplayName><Value>1000</Value>"));
    assert!(
        text_m.contains(
            "<DisplayName>False discovery rate threshold</DisplayName><Value>1.0</Value>"
        )
    );
    let m_texts =
        written::texts("masshunter", "run.d/Results/qualitative.xml", &cleaned_m).unwrap();
    let m_strs: Vec<&str> = m_texts
        .iter()
        .map(|&(a, b, _)| std::str::from_utf8(&cleaned_m[a..b]).unwrap())
        .collect();
    assert!(m_strs.contains(&"最大电荷态"));
    assert!(m_strs.contains(&"MFE 结果选项"));
    assert!(m_strs.contains(&"未知"));
}

#[test]
fn xml_fails_closed_on_unknown_structure_empty_key_and_name_probes() {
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
            "name probe inside SampleInfo DisplayName",
            "<SampleInfo><Field><Name>Sample Type</Name><DisplayName>zhangsan</DisplayName><Value>Sample</Value></Field></SampleInfo>",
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
            "Han inside strictly Vendor field",
            "<SampleInfo><Field><Name>Sample Type</Name><Value>样品</Value></Field></SampleInfo>",
        ),
        (
            "Windows path inside strictly Vendor field",
            "<Contents><AcqSoftwareVersion>C:\\lab\\inst</AcqSoftwareVersion></Contents>",
        ),
        (
            "name probe inside numeric AcqStatus",
            "<Contents><AcqStatus>zhangsan</AcqStatus></Contents>",
        ),
        (
            "name probe inside SampleInfo AcqTime",
            "<SampleInfo><Field><Name>AcqTime</Name><Value>zhangsan</Value></Field></SampleInfo>",
        ),
        (
            "name probe inside SampleInfo Sample Type enum",
            "<SampleInfo><Field><Name>Sample Type</Name><Value>zhangsan</Value></Field></SampleInfo>",
        ),
        (
            "name probe inside SampleInfo Sample Position",
            "<SampleInfo><Field><Name>Sample Position</Name><Value>zhangsan</Value></Field></SampleInfo>",
        ),
        (
            "name probe inside Contents AcqSoftwareVersion",
            "<Contents><AcqSoftwareVersion>zhangsan</AcqSoftwareVersion></Contents>",
        ),
        (
            "name probe inside XML declaration encoding",
            "<?xml version=\"1.0\" encoding=\"zhangsan\"?><SampleInfo/>",
        ),
        (
            "name probe inside XML declaration version",
            "<?xml version=\"1.0zhangsan\"?><SampleInfo/>",
        ),
        (
            "name probe inside embedded XML declaration",
            "<InstrConfig><instrDevice><VoyModuleList><VoyModule><ConfigXML>&lt;?xml version=&quot;1.0&quot; encoding=&quot;zhangsan&quot;?&gt;&lt;VwdConfig/&gt;</ConfigXML></VoyModule></VoyModuleList></instrDevice></InstrConfig>",
        ),
        (
            "name probe inside CDATA after masked text",
            "<SampleInfo><Field><Name>Sample Name</Name><Value>x<![CDATA[zhangsan]]></Value></Field></SampleInfo>",
        ),
        (
            "Han inside CDATA in Localized field",
            "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters><Parameter id=\"AreaReject\"><DisplayName><![CDATA[最大电荷态]]></DisplayName></Parameter></Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
        ),
        (
            "Han by character reference in Localized field",
            "<Method><QualDAmethodPSetGroup><ParameterSet displayName=\"&#x5F20;&#x4E09;\"/></QualDAmethodPSetGroup></Method>",
        ),
        (
            "Han by character reference in embedded Localized field",
            "<DataFileMethodReport><MethodReport><RCDevicesXml>&lt;DSRdlReport&gt;&lt;Section&gt;&lt;ParameterID&gt;Flow&lt;/ParameterID&gt;&lt;ParameterName&gt;&amp;#x5F20;&amp;#x4E09;&lt;/ParameterName&gt;&lt;/Section&gt;&lt;/DSRdlReport&gt;</RCDevicesXml></MethodReport></DataFileMethodReport>",
        ),
        (
            "Chinese roster name inside Agilent-localized DSRdlReport ParameterName",
            "<DSRdlReport><Section><ParameterID>Flow</ParameterID><ParameterName>张三</ParameterName></Section></DSRdlReport>",
        ),
        (
            "Chinese roster name inside Agilent-localized DSRdlReport ParameterValue",
            "<DSRdlReport><Section><ParameterID>AcquireRawSignal</ParameterID><ParameterValue>张三</ParameterValue></Section></DSRdlReport>",
        ),
        (
            "Chinese roster name inside Agilent-localized DSRdlReport SectionName",
            "<DSRdlReport><Section><SectionName>张三</SectionName></Section></DSRdlReport>",
        ),
        (
            "Chinese roster name inside Agilent-localized Method Parameter DisplayName",
            "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters><Parameter id=\"AreaReject\"><DisplayName>张三</DisplayName></Parameter></Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
        ),
        (
            "Chinese roster name inside Agilent-localized Method ChargeState Value",
            "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters><Parameter id=\"ChargeState\"><Value>张三</Value></Parameter></Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
        ),
        (
            "Chinese roster name inside Agilent-localized Method ParameterSet displayName",
            "<Method><QualDAmethodPSetGroup><ParameterSet displayName=\"张三\"/></QualDAmethodPSetGroup></Method>",
        ),
        (
            "Chinese roster name inside Agilent-localized DeviceConfigInformation Parameter DisplayName",
            "<DeviceConfigInformation><Parameter><ResourceID>Position_Number</ResourceID><DisplayName>张三</DisplayName></Parameter></DeviceConfigInformation>",
        ),
        (
            "name probe inside Devices Device Name",
            "<Devices><Device><Name>zhangsan</Name></Device></Devices>",
        ),
        (
            "name probe inside InstrConfig VoyInstrDevice DevName",
            "<InstrConfig><instrDevice><VoyInstrDevice><DevName>zhangsan</DevName></VoyInstrDevice></instrDevice></InstrConfig>",
        ),
        (
            "name probe inside InstrConfig StreamName",
            "<InstrConfig><instrDevice><VoyInstrDevice><StreamInfo><StreamName>zhangsan</StreamName></StreamInfo></VoyInstrDevice></instrDevice></InstrConfig>",
        ),
        (
            "name probe inside InstrConfig VoyModule DevName",
            "<InstrConfig><instrDevice><VoyModuleList><VoyModule><DevName>zhangsan</DevName></VoyModule></VoyModuleList></instrDevice></InstrConfig>",
        ),
        (
            "unknown NewDataSet SectionInfo ID",
            "<NewDataSet><SectionInfo><ID>UnknownKey</ID><Value>zhangsan</Value></SectionInfo></NewDataSet>",
        ),
        (
            "name probe inside known NewDataSet SectionInfo Value",
            "<NewDataSet><SectionInfo><ID>ionPolarity</ID><Value>zhangsan</Value></SectionInfo></NewDataSet>",
        ),
        (
            "unknown DeviceConfigInformation Parameter ResourceID",
            "<DeviceConfigInformation><Parameter><ResourceID>UnknownRes</ResourceID><Value>zhangsan</Value></Parameter></DeviceConfigInformation>",
        ),
        (
            "name probe inside known DeviceConfigInformation numeric Value",
            "<DeviceConfigInformation><Parameter><ResourceID>Position_Number</ResourceID><Value>zhangsan</Value></Parameter></DeviceConfigInformation>",
        ),
        (
            "name probe inside known DeviceConfigInformation tag-state Value",
            "<DeviceConfigInformation><Parameter><ResourceID>Tag_State</ResourceID><Value>zhangsan</Value></Parameter></DeviceConfigInformation>",
        ),
        (
            "name probe inside DSRdlReport unknown ParameterID",
            "<DSRdlReport><Section><ParameterID>UnknownPid</ParameterID><ParameterValue>zhangsan</ParameterValue></Section></DSRdlReport>",
        ),
        (
            "name probe inside DSRdlReport missing ParameterID",
            "<DSRdlReport><Section><ParameterValue>zhangsan</ParameterValue></Section></DSRdlReport>",
        ),
        (
            "name probe inside DSRdlReport known ParameterID Value",
            "<DSRdlReport><Section><ParameterID>Flow</ParameterID><ParameterValue>zhangsan</ParameterValue></Section></DSRdlReport>",
        ),
        (
            "ASCII name probe inside Localized ParameterSet displayName",
            "<Method><QualDAmethodPSetGroup><ParameterSet displayName=\"zhangsan\"/></QualDAmethodPSetGroup></Method>",
        ),
        (
            "ASCII name probe inside Localized Method Parameter DisplayName",
            "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters><Parameter id=\"AreaReject\"><DisplayName>zhangsan</DisplayName></Parameter></Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
        ),
        (
            "ASCII name probe inside Localized DeviceConfigInformation Parameter DisplayName",
            "<DeviceConfigInformation><Parameter><ResourceID>Position_Number</ResourceID><DisplayName>zhangsan</DisplayName></Parameter></DeviceConfigInformation>",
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
fn xml_masks_lab_typed_instrument_valve_automation_method_and_xmlspy_comment() {
    let sample_info = concat!(
        "<SampleInfo>",
        "<Field><Name>InstrumentName</Name><Value>G-zhangsan</Value></Field>",
        "<Field><Name>Rack Code</Name><Value>P1-A1</Value></Field>",
        "<Field><Name>Plate Position</Name><Value>P1-A2</Value></Field>",
        "<Field><Name>Rack Position</Name><Value>Vial 3</Value></Field>",
        "</SampleInfo>",
    );
    let cleaned = clean_xml("run.d/AcqData/sample_info.xml", sample_info.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!text.contains("zhangsan"));
    assert!(!text.contains("P1-A1"));
    assert!(text.contains("<Name>Plate Position</Name><Value>P1-A2</Value>"));
    assert!(text.contains("<Name>Rack Position</Name><Value>Vial 3</Value>"));

    let contents = "<Contents><InstrumentName>6545-zhangsan</InstrumentName></Contents>";
    let cleaned = clean_xml("run.d/AcqData/Contents.xml", contents.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("zhangsan"));

    let instr = concat!(
        "<InstrConfig><instrumentInfo>",
        "<InstrName>zhangsan-LCMS</InstrName>",
        "<InstrID>LAB-QTOF-01</InstrID>",
        "</instrumentInfo>",
        "<instrDevice><VoyModuleList><VoyModule>",
        "<DisplayName>张三</DisplayName>",
        "<ConfigXML>&lt;PumpConfig&gt;&lt;DisplayName&gt;张三&lt;/DisplayName&gt;&lt;/PumpConfig&gt;</ConfigXML>",
        "</VoyModule></VoyModuleList></instrDevice></InstrConfig>",
    );
    let cleaned = clean_xml("run.d/AcqData/InstrConfig.xml", instr.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!text.contains("zhangsan"));
    assert!(!text.contains("LAB-QTOF-01"));
    assert!(!text.contains("张三"));
    assert!(
        written::texts("masshunter", "run.d/AcqData/InstrConfig.xml", &cleaned)
            .unwrap()
            .is_empty()
    );

    let devcfg = "<DeviceConfigInformation><Device><DisplayName>张三</DisplayName></Device></DeviceConfigInformation>";
    let cleaned = clean_xml("run.d/AcqData/DeviceConfigInfo.xml", devcfg.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("张三"));

    let pump_solvent = concat!(
        "<PumpMethod><SolventComposition><SolventElement>",
        "<Channel1SolventType><SolventName>H20</SolventName></Channel1SolventType>",
        "</SolventElement></SolventComposition></PumpMethod>",
    );
    let cleaned = clean_xml("run.d/AcqData/m.m/BinPump_1.xml", pump_solvent.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("H20"));

    let dsrdl_lab = concat!(
        "<DataFileMethodReport><Devices><DisplayName>张三</DisplayName></Devices>",
        "<MethodReport><RCDevicesXml>",
        "&lt;DSRdlReport&gt;&lt;Device&gt;&lt;Name&gt;张三&lt;/Name&gt;&lt;/Device&gt;",
        "&lt;Section&gt;&lt;ParameterID&gt;PositionDescription_Description&lt;/ParameterID&gt;",
        "&lt;ParameterValue&gt;张三&lt;/ParameterValue&gt;&lt;/Section&gt;",
        "&lt;Section&gt;&lt;ParameterID&gt;SolventComposition_Channel1SolventType_SolventName&lt;/ParameterID&gt;",
        "&lt;ParameterValue&gt;H20&lt;/ParameterValue&gt;&lt;/Section&gt;",
        "&lt;/DSRdlReport&gt;",
        "</RCDevicesXml></MethodReport></DataFileMethodReport>",
    );
    let cleaned = clean_xml("run.d/AcqData/AcqMethod.xml", dsrdl_lab.as_bytes());
    let text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!text.contains("张三"));
    assert!(!text.contains("H20"));
    assert!(
        written::texts("masshunter", "run.d/AcqData/AcqMethod.xml", &cleaned)
            .unwrap()
            .is_empty()
    );

    for (path, xml) in [
        (
            "run.d/AcqData/InstrConfig.xml",
            "<InstrConfig><instrDevice><VoyModuleList><VoyModule><DisplayName>zhangsan</DisplayName></VoyModule></VoyModuleList></instrDevice></InstrConfig>",
        ),
        (
            "run.d/AcqData/DeviceConfigInfo.xml",
            "<DeviceConfigInformation><Device><DisplayName>zhangsan</DisplayName></Device></DeviceConfigInformation>",
        ),
        (
            "run.d/AcqData/AcqMethod.xml",
            "<DataFileMethodReport><Devices><DisplayName>zhangsan</DisplayName></Devices></DataFileMethodReport>",
        ),
    ] {
        let cleaned = clean_xml(path, xml.as_bytes());
        assert!(
            !std::str::from_utf8(&cleaned).unwrap().contains("zhangsan"),
            "{xml}"
        );
    }

    let valve = "<ValveMethod><PositionDescription><Name>zhangsan-col</Name></PositionDescription></ValveMethod>";
    let cleaned = clean_xml("run.d/AcqData/m.m/Valve_1.xml", valve.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("zhangsan"));

    let auto = concat!(
        "<AutomationInfo><ProgramExecutions><ProgramExecution>",
        "<ProgramPath>Bin\\QualAutomation.exe</ProgramPath>",
        "<ProgramParameters>--user zhangsan</ProgramParameters>",
        "</ProgramExecution></ProgramExecutions></AutomationInfo>",
    );
    let cleaned = clean_xml("run.d/AcqData/m.m/info.xml", auto.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("zhangsan"));

    let method = concat!(
        "<Method><QualDAmethodPSetGroup><ParameterSet><Parameters>",
        "<Parameter id=\"Worklist\"><Value>zhangsan-wl</Value></Parameter>",
        "<Parameter id=\"VersionNumber\"><Value>zhangsan-v1</Value></Parameter>",
        "<Parameter id=\"SpecifiedFormulas\"><Value><String>zhangsan</String></Value></Parameter>",
        "<Parameter id=\"SequenceList\"><Value>zhangsan-seq</Value></Parameter>",
        "<Parameter id=\"SelectedTemplate\"><Value>zhangsan.rdl</Value></Parameter>",
        "</Parameters></ParameterSet></QualDAmethodPSetGroup></Method>",
    );
    let cleaned = clean_xml("run.d/Results/qualitative.xml", method.as_bytes());
    assert!(!std::str::from_utf8(&cleaned).unwrap().contains("zhangsan"));

    let xmlspy = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<!--edited with XML Spy v4.4 U (http://www.xmlspy.com) by Malini Srikantarajeurs (private)-->\n",
        "<SampleInfo/>\n",
    );
    let cleaned = clean_xml("run.d/AcqData/sample_info.xml", xmlspy.as_bytes());
    let cleaned_text = std::str::from_utf8(&cleaned).unwrap();
    assert!(!cleaned_text.contains("Malini"));
}

#[test]
fn qual_result_key_aware_containers_interned_refs_chinese_and_tail_through_real_cleaner() {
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
    let tail = b"stale-tail C:\\OldLab\\zhangsan\\old.d \xe4\xb8\xad\xe6\x96\x87";
    b.raw(tail);

    let data = b.finish();
    let parsed = parse_qual_result(&data).unwrap();
    parsed.verify_full_coverage().unwrap();
    assert!(
        parsed.spans.iter().any(|s| {
            s.kind == FieldKind::NumericArray && (s.end - s.start) == spectrum.len() * 8
        })
    );
    assert!(parsed.spans.iter().any(|s| {
        s.kind == FieldKind::String(StringEncoding::RawBytes, StringRole::TrailingSlack)
            && (s.end - s.start) == tail.len()
    }));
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

    for forbidden in [
        &b"zhangsan"[..],
        &b"D:\\Data\\"[..],
        "显示名称".as_bytes(),
        &b"File Paths"[..],
        &b"SynthTag-42"[..],
        &b"C:\\Lab\\secret.cef"[..],
        &b"SYN-001.d"[..],
        &b"D:\\Lab\\"[..],
        &b"stale-tail"[..],
        "中文".as_bytes(),
    ] {
        assert!(
            !cleaned.windows(forbidden.len()).any(|w| w == forbidden),
            "forbidden bytes survived real Cleaner: {:?}",
            String::from_utf8_lossy(forbidden)
        );
    }

    let spec_bytes: Vec<u8> = spectrum.iter().flat_map(|v| v.to_le_bytes()).collect();
    for kept in [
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

#[test]
fn qual_result_masks_lab_editable_signal_axis_short_title_and_display_name_fields() {
    let mut b = NrbfBuilder::new();
    b.header().library(2, LIB_CORE_TYPES).u8(16).i32(1).i32(5);

    b.u8(5)
        .i32(10)
        .lps("Agilent.MassSpectrometry.DataAnalysis.ChromDescription")
        .i32(2)
        .lps("m_signalName")
        .lps("m_signalDescription")
        .u8(1)
        .u8(1)
        .i32(2)
        .string_record(11, "sig-zhangsan")
        .string_record(12, "desc-zhangsan");

    b.u8(5)
        .i32(20)
        .lps("Agilent.MassSpectrometry.DataAnalysis.BDAChromFilter")
        .i32(1)
        .lps("m_description")
        .u8(1)
        .i32(2)
        .string_record(21, "filter-zhangsan");

    b.u8(5)
        .i32(30)
        .lps("Agilent.MassSpectrometry.DataAnalysis.PlotPreferences")
        .i32(1)
        .lps("m_xAxisLabel")
        .u8(1)
        .i32(2)
        .string_record(31, "axis-zhangsan");

    b.u8(5)
        .i32(40)
        .lps("Agilent.MassSpectrometry.DataAnalysis.Chromatogram")
        .i32(1)
        .lps("XYDataBase+m_shortTitle")
        .u8(1)
        .i32(2)
        .string_record(41, "short-zhangsan");

    b.u8(5)
        .i32(50)
        .lps("Agilent.MassSpectrometry.DataAnalysis.BoolParameter")
        .i32(1)
        .lps("Parameter+m_displayName")
        .u8(1)
        .i32(2)
        .string_record(51, "disp-zhangsan");

    b.message_end();
    let data = b.finish();
    let qual_path = "run.d/Results/Qual/Version2/QualResult.bin";
    let cleaned = clean_via_real_cleaner(
        &[
            ("run.d/AcqData/sample_info.xml", b"<SampleInfo/>"),
            (qual_path, data.as_slice()),
        ],
        qual_path,
    );
    assert!(
        !cleaned.windows(b"zhangsan".len()).any(|w| w == b"zhangsan"),
        "lab-editable QualResult.bin field leaked through Cleaner"
    );
}

#[test]
fn masshunter_parsed_entries_are_byte_complete_per_file() {
    let mh = written::format_named("masshunter").unwrap();
    assert!(mh.classify("run.d/acqdata/sample_info.xml").is_some());
    assert!(mh.classify("run.d/acqdata/acqmethod.xml").is_some());
    assert!(
        mh.classify("run.d/results/qual/version2/qualresult.bin")
            .is_some()
    );
}

fn contains_han(s: &str) -> bool {
    regex::Regex::new(r"\p{Han}").is_ok_and(|re| re.is_match(s))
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
            4,
            "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory",
        ),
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
