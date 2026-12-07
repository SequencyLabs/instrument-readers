//! The text fields a reader locates that the cleaner keeps as the lab's software wrote them (`written::texts`), and
//! the check that a clean copy writes each one it translates in place of that field alone (`measure::changed`).

#![allow(clippy::unwrap_used)]

use sequency_instruments::written::{
    self,
    measure::{self, Shipped, Translated},
};

const SCA: &str =
    "  序 号\t点号\t  数 值 \t  波 长\t峰谷类型\t\r\n1\t69\t0.1925\t332.0\tApex\t\r\n";

/// The peak table as the lab's software writes it, in GBK, as the format declares.
fn lab() -> Vec<u8> {
    encoding_rs::GBK.encode(SCA).0.into_owned()
}

fn fields<'a>(data: &'a [u8], spans: &[(usize, usize, u8)]) -> Vec<&'a str> {
    spans
        .iter()
        .map(|&(a, b, _)| std::str::from_utf8(&data[a..b]).unwrap())
        .collect()
}

#[test]
fn a_uv_peak_tables_text_fields_are_its_column_headers() {
    let data = SCA.as_bytes();
    let spans = written::texts("uv", "TBP-1.sca", data).unwrap();
    assert_eq!(
        fields(data, &spans),
        ["序 号", "点号", "数 值", "波 长", "峰谷类型"]
    );
    assert!(written::texts("uv", "TBP-1.all", data).unwrap().is_empty());
}

#[test]
fn an_openlab_files_text_fields_are_those_it_keeps_and_never_one_it_masks() {
    let data = r#"<?xml version="1.0"?><!-- 注释 --><ACAML><Doc><Name>样品盘</Name><Message A="前">进样：1 采集已完成</Message><SampleName>李四</SampleName><RunOperator>gaopz</RunOperator></Doc></ACAML>"#.as_bytes();
    let spans = written::texts("openlab", "R.rslt/R.acaml", data).unwrap();
    assert_eq!(fields(data, &spans), ["样品盘", "前", "进样：1 采集已完成"]);
}

fn shipped<'a>(lab: &'a [u8], copy: &'a [u8], translated: Vec<Translated<'a>>) -> Vec<Shipped<'a>> {
    let mut out = vec![Shipped {
        lab_path: "TBP-1.spe",
        lab: b"",
        path: "TBP-1.spe",
        input: b"",
        copy: None,
        translated: Vec::new(),
    }];
    out.push(Shipped {
        lab_path: "TBP-1.sca",
        lab,
        path: "TBP-1.sca",
        input: lab,
        copy: Some(copy),
        translated,
    });
    out
}

#[test]
fn a_copy_that_writes_each_header_in_english_in_its_place_passes() {
    let lab = &lab();
    let copy = SCA
        .replace("峰谷类型", "Peak type")
        .replace("点号", "Point");
    let at = |s: &str| SCA.find(s).unwrap();
    let translated = vec![
        Translated {
            at: at("点号"),
            was: "点号".as_bytes(),
            english: b"Point",
        },
        Translated {
            at: at("峰谷类型"),
            was: "峰谷类型".as_bytes(),
            english: b"Peak type",
        },
    ];
    assert!(
        measure::changed(&shipped(lab, copy.as_bytes(), translated))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_translation_outside_a_text_field_or_of_more_than_its_field_is_refused() {
    let lab = &lab();
    let copy = SCA.replace("0.1925", "Abs");
    let outside = vec![Translated {
        at: SCA.find("0.1925").unwrap(),
        was: b"0.1925",
        english: b"Abs",
    }];
    assert!(matches!(
        measure::changed(&shipped(lab, copy.as_bytes(), outside)),
        Err(written::Error::Refused(measure::MISTRANSLATED))
    ));
    let copy = SCA.replace("点号\t  数 值", "Point and value");
    let across = vec![Translated {
        at: SCA.find("点号").unwrap(),
        was: "点号\t  数 值".as_bytes(),
        english: b"Point and value",
    }];
    assert!(matches!(
        measure::changed(&shipped(lab, copy.as_bytes(), across)),
        Err(written::Error::Refused(measure::MISTRANSLATED))
    ));
}

#[test]
fn a_copy_that_changes_more_than_it_says_it_translated_fails_its_check() {
    let lab = &lab();
    let copy = SCA
        .replace("峰谷类型", "Peak type")
        .replace("0.1925", "0.1926");
    let translated = vec![Translated {
        at: SCA.find("峰谷类型").unwrap(),
        was: "峰谷类型".as_bytes(),
        english: b"Peak type",
    }];
    assert_eq!(
        measure::changed(&shipped(lab, copy.as_bytes(), translated)).unwrap(),
        ["TBP-1.sca"]
    );
}

const RDL: &str = r#"<Report><Fields><Field Name="SAMPLE_TYPE" /></Fields><ReportParameters><ReportParameter Name="ReportName" /></ReportParameters><Value>样品名称</Value><Value>=Choose(Fields!SAMPLE_TYPE.Value, "校正", "空白") &amp; Parameters!ReportName.Value</Value></Report>"#;

/// A report template shipped as `copy`, which writes `english` for each Chinese text of `RDL` in order.
fn report(
    copy: &str,
    english: &[(&'static str, &'static str)],
) -> Result<Vec<String>, written::Error> {
    let translated = english
        .iter()
        .map(|&(was, english)| Translated {
            at: RDL.find(was).unwrap(),
            was: was.as_bytes(),
            english: english.as_bytes(),
        })
        .collect();
    let shipped = vec![Shipped {
        lab_path: "Short.rdl",
        lab: RDL.as_bytes(),
        path: "Short.rdl",
        input: RDL.as_bytes(),
        copy: Some(copy.as_bytes()),
        translated,
    }];
    measure::changed(&shipped)
}

#[test]
fn a_report_templates_text_fields_are_its_static_text_and_its_expressions_strings() {
    let spans = written::texts("openlab", "Short.rdl", RDL.as_bytes()).unwrap();
    let chinese: Vec<&str> = fields(RDL.as_bytes(), &spans)
        .into_iter()
        .filter(|f| !f.is_ascii())
        .collect();
    assert_eq!(chinese, ["样品名称", "校正", "空白"]);
}

#[test]
fn a_report_template_whose_strings_alone_are_in_english_passes_and_one_whose_code_changed_is_refused()
 {
    let english = [
        ("样品名称", "Sample name"),
        ("校正", "Calibration"),
        ("空白", "Blank"),
    ];
    let copy = RDL
        .replace("样品名称", "Sample name")
        .replace("校正", "Calibration")
        .replace("空白", "Blank");
    assert!(report(&copy, &english).unwrap().is_empty());
    let broken = [
        ("样品名称", "Sample name"),
        ("校正", "A\" &amp; Fields!GONE.Value &amp; \""),
        ("空白", "Blank"),
    ];
    let copy = RDL
        .replace("样品名称", "Sample name")
        .replace("校正", broken[1].1)
        .replace("空白", "Blank");
    assert!(matches!(
        report(&copy, &broken),
        Err(written::Error::Refused(
            sequency_instruments::openlab::report::UNRESOLVED
        ))
    ));
}

#[test]
fn a_report_template_naming_a_field_it_does_not_define_is_refused() {
    let unresolved = RDL.replace("Fields!SAMPLE_TYPE", "Fields!峰_保留时间");
    assert!(matches!(
        sequency_instruments::openlab::report::code("short.rdl", unresolved.as_bytes()),
        Err(written::Error::Refused(
            sequency_instruments::openlab::report::UNRESOLVED
        ))
    ));
}

#[test]
fn a_report_expression_written_with_character_references_or_naming_by_a_string_holds_no_text() {
    let opaque = r#"<Report><Value>&#61;1+2 &amp; &quot;样品&quot;</Value><Value>=First(Fields.Item("名称").Value, "数据")</Value><DataSet Name="数据" /></Report>"#;
    let spans = written::texts("openlab", "Short.rdl", opaque.as_bytes()).unwrap();
    assert!(
        fields(opaque.as_bytes(), &spans)
            .iter()
            .all(|f| f.is_ascii())
    );
}

#[test]
fn a_report_resolves_single_quoted_names_and_refuses_an_item_it_does_not_define() {
    let code = sequency_instruments::openlab::report::code;
    let quoted = r#"<Report><Field Name='F' /><Value>=Fields!F.Value &amp; Fields.Item("F").Value</Value></Report>"#;
    assert_eq!(code("short.rdl", quoted.as_bytes()).unwrap().len(), 1);
    let missing = quoted.replace(r#"Item("F")"#, r#"Item("Missing")"#);
    assert!(matches!(
        code("short.rdl", missing.as_bytes()),
        Err(written::Error::Refused(
            sequency_instruments::openlab::report::UNRESOLVED
        ))
    ));
}

#[test]
fn a_report_check_reads_references_as_xml_does_and_never_mistakes_a_label_for_one() {
    let code = sequency_instruments::openlab::report::code;
    let refused = |template: &str| {
        matches!(
            code("short.rdl", template.as_bytes()),
            Err(written::Error::Refused(
                sequency_instruments::openlab::report::UNRESOLVED
            ))
        )
    };
    let base =
        r#"<Report><Field Name="F" /><DataSet Name="Sample" /><Value>EXPRESSION</Value></Report>"#;
    assert!(refused(
        &base.replace("EXPRESSION", "&#61;Fields!Missing.Value")
    ));
    assert!(refused(
        &base.replace("EXPRESSION", "=Fields.Item(&#34;Missing&#34;).Value")
    ));
    let lab = base.replace("EXPRESSION", r#"="样品" &amp; Fields!F.Value"#);
    let copy = lab.replace("样品", "Sample");
    let shipped = vec![Shipped {
        lab_path: "Short.rdl",
        lab: lab.as_bytes(),
        path: "Short.rdl",
        input: lab.as_bytes(),
        copy: Some(copy.as_bytes()),
        translated: vec![Translated {
            at: lab.find("样品").unwrap(),
            was: "样品".as_bytes(),
            english: b"Sample",
        }],
    }];
    assert!(measure::changed(&shipped).unwrap().is_empty());
}

#[test]
fn a_report_check_ignores_definitions_in_comments_and_reference_like_words_in_labels() {
    let code = sequency_instruments::openlab::report::code;
    let commented =
        r#"<Report><!-- <Field Name="Missing" /> --><Value>=Fields!Missing.Value</Value></Report>"#;
    assert!(matches!(
        code("short.rdl", commented.as_bytes()),
        Err(written::Error::Refused(
            sequency_instruments::openlab::report::UNRESOLVED
        ))
    ));
    let label = r#"<Report><Field Name="F" /><Value>="Cannot find Fields!Missing" &amp; Fields.Item("F").Value</Value></Report>"#;
    assert_eq!(code("short.rdl", label.as_bytes()).unwrap().len(), 1);
    let custom = r#"<Report><Value>=Code.Item("Fields!Missing")</Value></Report>"#;
    assert_eq!(code("short.rdl", custom.as_bytes()).unwrap().len(), 1);
}

#[test]
fn an_openlab_file_after_a_line_break_still_gives_its_text_fields() {
    let data = "\n<Report><Value>样品</Value></Report>".as_bytes();
    let spans = written::texts("openlab", "Short.rdl", data).unwrap();
    assert_eq!(fields(data, &spans), ["样品"]);
}
