//! The default-deny self-check of an mzML document: every byte must be one the writer can write.
//!
//! The check refuses, with the byte offset and a closed reason:
//!
//! - any byte that is not printable ASCII or a newline, so no Chinese in any encoding and no full-width digits;
//! - any declaration but the writer's, and any entity, character reference, comment, CDATA section, DTD or
//!   processing instruction;
//! - any element outside its place in the writer's tree, any element in another namespace, and any namespace
//!   declaration but the default mzML one;
//! - any attribute the writer does not write on that element, and any attribute value that is not, by position, a
//!   fixed literal, an ASCII count or index, the run's [`ExportId`], `scan=N` or `chromatogram=N` from its position, or, on a `cvParam`, an accession and name pair from the writer's table with a number or empty value;
//! - any text but whitespace between elements, and in `<binary>`, anything but canonical base64 whose length is the
//!   array's `encodedLength` and that decodes (and inflates) to exactly the parent's `defaultArrayLength` 64-bit
//!   floats, with no bytes after a zlib stream;
//! - any list whose `count` differs from its children, and any spectrum or chromatogram whose arrays are not exactly
//!   a pair the writer writes: m/z or wavelength and intensity for a spectrum, time and intensity for a chromatogram.
//!
//! It checks what each value may be, not which terms sit where: any term from the table may appear in any `cvParam`
//! slot, any number of times. So it proves no string but the writer's can be in the document, and that each array
//! has its declared length. It does not compare values with the run's; the tests do.

use std::io::Read as _;

use roxmltree::{Document, Node, NodeType, ParsingOptions};

use super::cv::{self, Value};
use super::{
    CV_MS, CV_UO, DATA_PROCESSING_ID, DECLARATION, INSTRUMENT_CONFIGURATION_ID, NAMESPACE,
    SOFTWARE_ID, SOFTWARE_VERSION, SOURCE_FILE_ID, SOURCE_LOCATION, Withheld, base64,
};
use crate::export::id::ExportId;

/// The largest document the check reads: `roxmltree` keeps byte positions as `u32`.
pub const MAX_DOCUMENT_BYTES: usize = u32::MAX as usize;

/// What a document that passes the check holds: each spectrum's and each chromatogram's array length, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub spectra: Vec<usize>,
    pub chromatograms: Vec<usize>,
}

fn fail<T>(at: usize, why: &'static str) -> Result<T, Withheld> {
    Err(Withheld::SelfCheck { at, why })
}

/// Checks that `xml` is an mzML document the writer could have written for `id`, and returns its array lengths.
pub fn check(xml: &[u8], id: &ExportId) -> Result<Checked, Withheld> {
    if xml.len() > MAX_DOCUMENT_BYTES {
        return Err(Withheld::TooLarge);
    }
    if !xml.starts_with(DECLARATION.as_bytes()) {
        return fail(0, "the declaration is not the writer's");
    }
    if let Some(at) = xml
        .iter()
        .position(|&b| b != b'\n' && !(0x20..=0x7e).contains(&b))
    {
        return fail(at, "a byte is not printable ASCII");
    }
    if let Some(at) = memchr::memchr(b'&', xml) {
        return fail(at, "an entity or character reference");
    }
    if let Some(at) = memchr::memmem::find(xml, b"<!") {
        return fail(at, "a comment, CDATA section or DTD");
    }
    if let Some(at) = memchr::memmem::find(&xml[DECLARATION.len()..], b"<?") {
        return fail(
            DECLARATION.len() + at,
            "a processing instruction or second declaration",
        );
    }
    let Ok(text) = std::str::from_utf8(xml) else {
        return fail(0, "not UTF-8");
    };
    let Ok(doc) = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            ..ParsingOptions::default()
        },
    ) else {
        return fail(0, "not well-formed XML");
    };
    let mut ctx = Context {
        run_id: id.as_str(),
        out: Checked::default(),
        array_len: 0,
        arrays: Vec::new(),
    };
    for node in doc.root().children() {
        ctx.node(node, "")?;
    }
    Ok(ctx.out)
}

#[derive(Clone, Copy)]
enum Rule {
    Literal(&'static str),
    Count,
    Index,
    Run,
    Source,
    SpectrumId,
    ChromatogramId,
}

const COUNT: (&str, Rule) = ("count", Rule::Count);

/// The attributes an element may carry, each required, with the rule its value must meet. `cv` and `cvParam` are
/// checked on their own.
fn attributes(name: &str) -> &'static [(&'static str, Rule)] {
    match name {
        "mzML" => &[("version", Rule::Literal("1.1.0"))],
        "cvList"
        | "sourceFileList"
        | "softwareList"
        | "instrumentConfigurationList"
        | "dataProcessingList"
        | "scanList"
        | "precursorList"
        | "selectedIonList"
        | "binaryDataArrayList" => &[COUNT],
        "spectrumList" | "chromatogramList" => &[
            COUNT,
            (
                "defaultDataProcessingRef",
                Rule::Literal(DATA_PROCESSING_ID),
            ),
        ],
        "sourceFile" => &[
            ("id", Rule::Source),
            ("name", Rule::Source),
            ("location", Rule::Literal(SOURCE_LOCATION)),
        ],
        "software" => &[
            ("id", Rule::Literal(SOFTWARE_ID)),
            ("version", Rule::Literal(SOFTWARE_VERSION)),
        ],
        "instrumentConfiguration" => &[("id", Rule::Literal(INSTRUMENT_CONFIGURATION_ID))],
        "dataProcessing" => &[("id", Rule::Literal(DATA_PROCESSING_ID))],
        "processingMethod" => &[
            ("order", Rule::Literal("1")),
            ("softwareRef", Rule::Literal(SOFTWARE_ID)),
        ],
        "run" => &[
            ("id", Rule::Run),
            (
                "defaultInstrumentConfigurationRef",
                Rule::Literal(INSTRUMENT_CONFIGURATION_ID),
            ),
            ("defaultSourceFileRef", Rule::Source),
        ],
        "spectrum" => &[
            ("index", Rule::Index),
            ("id", Rule::SpectrumId),
            ("defaultArrayLength", Rule::Count),
        ],
        "chromatogram" => &[
            ("index", Rule::Index),
            ("id", Rule::ChromatogramId),
            ("defaultArrayLength", Rule::Count),
        ],
        "binaryDataArray" => &[("encodedLength", Rule::Count)],
        _ => &[],
    }
}

/// The elements an element may hold.
fn children(parent: &str) -> &'static [&'static str] {
    match parent {
        "" => &["mzML"],
        "mzML" => &[
            "cvList",
            "fileDescription",
            "softwareList",
            "instrumentConfigurationList",
            "dataProcessingList",
            "run",
        ],
        "cvList" => &["cv"],
        "fileDescription" => &["fileContent", "sourceFileList"],
        "sourceFileList" => &["sourceFile"],
        "softwareList" => &["software"],
        "instrumentConfigurationList" => &["instrumentConfiguration"],
        "dataProcessingList" => &["dataProcessing"],
        "dataProcessing" => &["processingMethod"],
        "run" => &["spectrumList", "chromatogramList"],
        "spectrumList" => &["spectrum"],
        "spectrum" => &[
            "cvParam",
            "scanList",
            "precursorList",
            "binaryDataArrayList",
        ],
        "scanList" => &["cvParam", "scan"],
        "precursorList" => &["precursor"],
        "precursor" => &["isolationWindow", "selectedIonList", "activation"],
        "selectedIonList" => &["selectedIon"],
        "chromatogramList" => &["chromatogram"],
        "chromatogram" => &["cvParam", "product", "binaryDataArrayList"],
        "product" => &["isolationWindow"],
        "binaryDataArrayList" => &["binaryDataArray"],
        "binaryDataArray" => &["cvParam", "binary"],
        "fileContent"
        | "sourceFile"
        | "software"
        | "instrumentConfiguration"
        | "processingMethod"
        | "scan"
        | "isolationWindow"
        | "selectedIon"
        | "activation" => &["cvParam"],
        _ => &[],
    }
}

/// The element a list's `count` counts.
fn counted(list: &str) -> Option<&'static str> {
    Some(match list {
        "cvList" => "cv",
        "sourceFileList" => "sourceFile",
        "softwareList" => "software",
        "instrumentConfigurationList" => "instrumentConfiguration",
        "dataProcessingList" => "dataProcessing",
        "spectrumList" => "spectrum",
        "chromatogramList" => "chromatogram",
        "scanList" => "scan",
        "precursorList" => "precursor",
        "selectedIonList" => "selectedIon",
        "binaryDataArrayList" => "binaryDataArray",
        _ => return None,
    })
}

/// An unsigned ASCII decimal with no sign, no leading zero and at most ten digits.
fn unsigned(text: &str) -> Option<usize> {
    let ok = (1..=10).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    ok.then(|| text.parse().ok()).flatten()
}

/// A decimal as `format!("{f64}")` writes one: an optional `-`, ASCII digits, and an optional `.` and digits.
fn decimal(text: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let body = text.strip_prefix('-').unwrap_or(text);
    match body.split_once('.') {
        Some((whole, frac)) => digits(whole) && digits(frac),
        None => digits(body),
    }
}

struct Context<'a> {
    run_id: &'a str,
    out: Checked,
    /// The `defaultArrayLength` of the spectrum or chromatogram being checked.
    array_len: usize,
    /// The array kinds the spectrum or chromatogram being checked holds, in order.
    arrays: Vec<&'static str>,
}

impl Context<'_> {
    fn node(&mut self, node: Node<'_, '_>, parent: &str) -> Result<(), Withheld> {
        let at = node.range().start;
        match node.node_type() {
            NodeType::Element => self.element(node, parent),
            NodeType::Text if parent == "binary" => Ok(()),
            NodeType::Text => {
                if node
                    .text()
                    .unwrap_or_default()
                    .bytes()
                    .all(|b| b == b'\n' || b == b' ')
                {
                    Ok(())
                } else {
                    fail(at, "text outside a binary array")
                }
            }
            NodeType::Comment => fail(at, "a comment"),
            NodeType::PI => fail(at, "a processing instruction"),
            NodeType::Root => fail(at, "a second root"),
        }
    }

    fn element(&mut self, node: Node<'_, '_>, parent: &str) -> Result<(), Withheld> {
        let at = node.range().start;
        let name = node.tag_name().name();
        if node.tag_name().namespace() != Some(NAMESPACE) {
            return fail(at, "an element outside the mzML namespace");
        }
        let mut namespaces = node.namespaces();
        if !matches!(namespaces.next(), Some(ns) if ns.name().is_none() && ns.uri() == NAMESPACE)
            || namespaces.next().is_some()
        {
            return fail(at, "a namespace declaration but the default mzML one");
        }
        if !children(parent).contains(&name) {
            return fail(at, "an element out of place");
        }
        if node.attributes().any(|a| a.namespace().is_some()) {
            return fail(at, "an attribute in a namespace");
        }
        match name {
            "cvParam" => self.cv_param(node)?,
            "cv" => cv_entry(node)?,
            _ => self.attributes(node, name)?,
        }
        if let Some(child) = counted(name) {
            let n = node
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == child)
                .count();
            if node.attribute("count").and_then(unsigned) != Some(n) {
                return fail(at, "a count differs from the list's length");
            }
        }
        if matches!(name, "spectrum" | "chromatogram") {
            self.array_len = node
                .attribute("defaultArrayLength")
                .and_then(unsigned)
                .unwrap_or_default();
            self.arrays.clear();
        }
        if name == "binaryDataArray" {
            self.binary_array(node)?;
        }
        for child in node.children() {
            self.node(child, name)?;
        }
        let pairs: &[&[&str]] = match name {
            "spectrum" => &[
                &[cv::MZ_ARRAY.accession, cv::INTENSITY_ARRAY.accession],
                &[
                    cv::WAVELENGTH_ARRAY.accession,
                    cv::INTENSITY_ARRAY.accession,
                ],
            ],
            "chromatogram" => &[&[cv::TIME_ARRAY.accession, cv::INTENSITY_ARRAY.accession]],
            _ => return Ok(()),
        };
        if !pairs.contains(&self.arrays.as_slice()) {
            return fail(at, "a spectrum or chromatogram lacks its pair of arrays");
        }
        if name == "spectrum" {
            self.out.spectra.push(self.array_len);
        } else {
            self.out.chromatograms.push(self.array_len);
        }
        Ok(())
    }

    fn attributes(&self, node: Node<'_, '_>, name: &str) -> Result<(), Withheld> {
        let at = node.range().start;
        let rules = attributes(name);
        for attr in node.attributes() {
            let Some(&(_, rule)) = rules.iter().find(|(n, _)| *n == attr.name()) else {
                return fail(at, "an attribute the writer does not write");
            };
            let value = attr.value();
            let ok = match rule {
                Rule::Literal(lit) => value == lit,
                Rule::Count => unsigned(value).is_some(),
                Rule::Index => {
                    let next = if name == "spectrum" {
                        self.out.spectra.len()
                    } else {
                        self.out.chromatograms.len()
                    };
                    unsigned(value) == Some(next)
                }
                Rule::Run => value == self.run_id,
                Rule::Source => value == SOURCE_FILE_ID,
                Rule::SpectrumId => {
                    value.strip_prefix("scan=").and_then(unsigned)
                        == Some(self.out.spectra.len() + 1)
                }
                Rule::ChromatogramId => {
                    value.strip_prefix("chromatogram=").and_then(unsigned)
                        == Some(self.out.chromatograms.len() + 1)
                }
            };
            if !ok {
                return fail(at, "an attribute value the writer does not write there");
            }
        }
        if rules.iter().any(|(n, _)| node.attribute(*n).is_none()) {
            return fail(at, "a required attribute is missing");
        }
        Ok(())
    }

    fn cv_param(&self, node: Node<'_, '_>) -> Result<(), Withheld> {
        let at = node.range().start;
        const ALLOWED: [&str; 7] = [
            "cvRef",
            "accession",
            "name",
            "value",
            "unitCvRef",
            "unitAccession",
            "unitName",
        ];
        if node.attributes().any(|a| !ALLOWED.contains(&a.name())) {
            return fail(at, "a cvParam attribute the writer does not write");
        }
        let Some(term) = node.attribute("accession").and_then(cv::term) else {
            return fail(at, "an accession not in the writer's table");
        };
        if node.attribute("name") != Some(term.name)
            || node.attribute("cvRef") != Some(term.cv_ref())
        {
            return fail(at, "a cvParam name or cvRef differs from its accession's");
        }
        let value_ok = match (term.value, node.attribute("value")) {
            (Value::None, None | Some("")) => true,
            (Value::Number, Some(v)) => decimal(v),
            _ => false,
        };
        if !value_ok {
            return fail(at, "a cvParam value is not what its term takes");
        }
        match (
            node.attribute("unitAccession"),
            node.attribute("unitName"),
            node.attribute("unitCvRef"),
        ) {
            (None, None, None) => Ok(()),
            (Some(acc), Some(name), Some(cv_ref)) => match cv::unit(acc) {
                Some(u) if u.name == name && u.cv_ref() == cv_ref => Ok(()),
                _ => fail(at, "a unit not in the writer's table"),
            },
            _ => fail(at, "a partial unit"),
        }
    }

    fn binary_array(&mut self, node: Node<'_, '_>) -> Result<(), Withheld> {
        let at = node.range().start;
        let params: Vec<&str> = node
            .children()
            .filter(|c| c.is_element() && c.tag_name().name() == "cvParam")
            .filter_map(|c| c.attribute("accession"))
            .collect();
        let one_of = |terms: &[cv::Term]| {
            let found: Vec<&'static str> = terms
                .iter()
                .map(|t| t.accession)
                .filter(|a| params.contains(a))
                .collect();
            (found.len() == 1).then(|| found[0])
        };
        let (Some(_), Some(compression), Some(kind)) = (
            one_of(&[cv::FLOAT_64]),
            one_of(&[cv::NO_COMPRESSION, cv::ZLIB_COMPRESSION]),
            one_of(&[
                cv::MZ_ARRAY,
                cv::WAVELENGTH_ARRAY,
                cv::INTENSITY_ARRAY,
                cv::TIME_ARRAY,
            ]),
        ) else {
            return fail(
                at,
                "a binary array's terms are not one precision, compression and kind",
            );
        };
        if params.len() != 3 {
            return fail(
                at,
                "a binary array has a term the writer does not write there",
            );
        }
        let binaries: Vec<Node<'_, '_>> = node
            .children()
            .filter(|c| c.is_element() && c.tag_name().name() == "binary")
            .collect();
        let [binary] = binaries[..] else {
            return fail(at, "a binary array has no single binary");
        };
        if binary.children().any(|c| !c.is_text()) {
            return fail(binary.range().start, "a binary holding more than text");
        }
        let text = binary.text().unwrap_or_default();
        if node.attribute("encodedLength").and_then(unsigned) != Some(text.len()) {
            return fail(
                binary.range().start,
                "an encodedLength differs from the base64's length",
            );
        }
        let Some(bytes) = base64::decode(text.as_bytes()) else {
            return fail(
                binary.range().start,
                "a binary that is not canonical base64",
            );
        };
        let expected = self.array_len.saturating_mul(8);
        let decoded = if compression == cv::ZLIB_COMPRESSION.accession {
            let mut inflater = flate2::read::ZlibDecoder::new(&bytes[..]);
            let mut out = Vec::new();
            let read = (&mut inflater)
                .take(expected.saturating_add(1) as u64)
                .read_to_end(&mut out);
            if read.is_err() || usize::try_from(inflater.total_in()).ok() != Some(bytes.len()) {
                return fail(
                    binary.range().start,
                    "a zlib array that does not inflate exactly",
                );
            }
            out.len()
        } else {
            bytes.len()
        };
        if decoded != expected {
            return fail(
                binary.range().start,
                "an array's length differs from defaultArrayLength",
            );
        }
        self.arrays.push(kind);
        Ok(())
    }
}

/// A `cv` entry must be one of the writer's two, exactly.
fn cv_entry(node: Node<'_, '_>) -> Result<(), Withheld> {
    let at = node.range().start;
    let attrs: Vec<(&str, &str)> = node.attributes().map(|a| (a.name(), a.value())).collect();
    let ok = [CV_MS, CV_UO]
        .iter()
        .any(|&(id, full, uri)| attrs == [("id", id), ("fullName", full), ("URI", uri)]);
    if ok {
        Ok(())
    } else {
        fail(at, "a cv entry the writer does not write")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_ascii_decimals_only() {
        for good in ["0", "1", "-0", "12.5", "-3.25", "100000"] {
            assert!(decimal(good), "{good}");
        }
        for bad in [
            "",
            "-",
            ".5",
            "5.",
            "1e5",
            "NaN",
            "inf",
            "１２",
            "1,5",
            "+1",
            "0x10",
            "NB-2401-A",
        ] {
            assert!(!decimal(bad), "{bad}");
        }
        assert_eq!(unsigned("0"), Some(0));
        assert_eq!(unsigned("42"), Some(42));
        for bad in ["", "01", "-1", "１", "12345678901", "4 2"] {
            assert_eq!(unsigned(bad), None, "{bad}");
        }
    }
}
