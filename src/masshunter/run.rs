use std::collections::BTreeSet;

use roxmltree::Node;

use super::invalid;
use crate::binary::{file_name, is_py_space, py_strip};
use crate::error::{InstrumentError, Result};
use crate::xml::{decode_xml, find_text, named_children, named_descendants, parse_strict};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct MassHunterRun {
    pub sample_name: Option<String>,
    pub sample_type: Option<String>,
    pub acquired: Option<String>,
    pub operator: String,
    pub instrument: Option<String>,
    pub polarity: Option<String>,
    pub scans: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct MassHunterWorklistRow {
    pub id: Option<String>,
    pub sample_name: Option<String>,
    pub data_file: Option<String>,
    pub sample_type: Option<String>,
    pub vial: Option<String>,
    pub method: Option<String>,
    pub acquired: Option<String>,
}

#[must_use]
fn sample_info(content: Option<&[u8]>) -> Vec<(Option<String>, String)> {
    read_xml(content, |root| {
        named_descendants(root, "Field")
            .map(|f| {
                let value = find_text(f, &["Value"]).unwrap_or_default();
                (find_text(f, &["Name"]), py_strip(&value).to_owned())
            })
            .collect()
    })
    .unwrap_or_default()
}

#[must_use]
fn method_polarity(content: Option<&[u8]>) -> Option<String> {
    let text =
        crate::html::unescape(&String::from_utf8_lossy(content.unwrap_or_default())).into_owned();
    let found: BTreeSet<Option<&str>> = ion_polarities(&text)
        .into_iter()
        .map(|v| match v.to_lowercase().as_str() {
            "positive" | "pos" => Some("+"),
            "negative" | "neg" => Some("-"),
            _ => None,
        })
        .collect();
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(one), None) => one.map(str::to_owned),
        _ => None,
    }
}

pub fn read_run(
    sample_info_xml: Option<&[u8]>,
    contents_xml: Option<&[u8]>,
    devices_xml: Option<&[u8]>,
    msts_xml: Option<&[u8]>,
    acq_method_xml: Option<&[u8]>,
) -> Result<MassHunterRun> {
    let info = sample_info(sample_info_xml);
    let field = |name: &str| {
        info.iter()
            .rev()
            .find(|(n, _)| n.as_deref() == Some(name))
            .map(|(_, v)| v.as_str())
    };
    let nonempty = |v: Option<&str>| v.filter(|v| !v.is_empty()).map(str::to_owned);
    let scans = read_xml(msts_xml, |root| {
        named_descendants(root, "TimeSegment")
            .map(|segment| {
                let text = find_text(segment, &["NumOfScans"]).unwrap_or_default();
                py_int(&text).ok_or_else(|| invalid(format!("MSTS.xml gives {text:?} scans")))
            })
            .sum::<Result<i64>>()
    })
    .unwrap_or(Ok(0))?;
    let instrument = read_xml(devices_xml, |root| {
        let device = named_descendants(root, "Device").find(|d| {
            let name = find_text(*d, &["Name"]).unwrap_or_default();
            ["TOF", "MS", "QQQ"].iter().any(|n| name.contains(n))
        })?;
        let model = find_text(device, &["ModelNumber"]);
        Some(format!("Agilent {}", model.as_deref().unwrap_or("None")))
    })
    .flatten();
    let acquired = read_xml(contents_xml, |root| {
        stripped(find_text(root, &["AcquiredTime"]))
    })
    .flatten();
    Ok(MassHunterRun {
        sample_name: nonempty(field("Sample Name")),
        sample_type: nonempty(field("Sample Type")),
        acquired: acquired.or_else(|| nonempty(field("AcqTime"))),
        operator: field("OperatorName").unwrap_or_default().to_owned(),
        instrument,
        polarity: method_polarity(acq_method_xml),
        scans,
    })
}

pub fn read_worklist(content: &[u8]) -> Result<(Vec<MassHunterWorklistRow>, String)> {
    let text = decode_xml(content)
        .ok_or_else(|| InstrumentError::Xml("the worklist is not text".to_owned()))?;
    let doc = parse_strict(&text).map_err(|e| InstrumentError::Xml(e.to_string()))?;
    let root = doc.root_element();
    let rows = named_descendants(root, "JobData")
        .filter_map(|job| {
            let s = named_children(job, "SampleInfo").next()?;
            let text = |tag: &str| stripped(find_text(s, &[tag]));
            let file = |tag: &str| {
                text(tag)
                    .map(|p| file_name(&p).to_owned())
                    .filter(|f| !f.is_empty())
            };
            Some(MassHunterWorklistRow {
                id: find_text(job, &["ID"]),
                sample_name: text("Name"),
                data_file: file("DataFileName"),
                sample_type: text("SampleType"),
                vial: text("SamplePosition"),
                method: file("AcqMethod"),
                acquired: text("AcqTime"),
            })
        })
        .collect();
    let operator =
        stripped(find_text(root, &["WorklistInfo", "Params", "OperatorName"])).unwrap_or_default();
    Ok((rows, operator))
}

fn read_xml<T>(content: Option<&[u8]>, read: impl FnOnce(Node<'_, '_>) -> T) -> Option<T> {
    let text = decode_xml(content.filter(|c| !c.is_empty())?)?;
    Some(read(parse_strict(&text).ok()?.root_element()))
}

fn stripped(text: Option<String>) -> Option<String> {
    text.map(|t| py_strip(&t).to_owned())
        .filter(|t| !t.is_empty())
}

fn py_int(text: &str) -> Option<i64> {
    let t = py_strip(text);
    if text.is_empty() {
        return Some(0);
    }
    let (negative, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let well_formed = !digits.is_empty()
        && !digits.starts_with('_')
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    if !well_formed {
        return None;
    }
    let value = digits.replace('_', "").parse::<i64>().ok()?;
    Some(if negative { -value } else { value })
}

fn ion_polarities(text: &str) -> Vec<&str> {
    const ID: &str = "<ID>ionPolarity</ID>";
    const CLOSE: &str = "</Value>";
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find(ID).map(|i| at + i) {
        let rest = text[start + ID.len()..].trim_start_matches(is_py_space);
        let word = rest.strip_prefix("<Value>").and_then(|value| {
            let end = value
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(value.len());
            (end > 0 && value[end..].starts_with(CLOSE))
                .then(|| (&value[..end], &value[end + CLOSE.len()..]))
        });
        match word {
            Some((value, after)) => {
                found.push(value);
                at = text.len() - after.len();
            }
            None => at = start + 1,
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_s_xml_says_what_it_ran() {
        let run = read_run(
            Some(b"<S><Field><Name>Sample Name</Name><Value> TBP-1 </Value></Field></S>"),
            Some(
                "\u{feff}<C><AcquiredTime>2025-01-22T10:00:00+08:00</AcquiredTime></C>".as_bytes(),
            ),
            Some(b"<D><Device><Name>QTOF</Name><ModelNumber>G6530A</ModelNumber></Device></D>"),
            Some(b"<T><TimeSegment><NumOfScans>12</NumOfScans></TimeSegment></T>"),
            Some(b"&lt;ID&gt;ionPolarity&lt;/ID&gt;\r\n &lt;Value&gt;Negative&lt;/Value&gt;"),
        )
        .unwrap();
        assert_eq!(run.sample_name.as_deref(), Some("TBP-1"));
        assert_eq!(run.instrument.as_deref(), Some("Agilent G6530A"));
        assert_eq!((run.polarity.as_deref(), run.scans), (Some("-"), 12));
        assert!(
            read_run(
                None,
                Some(b"<cut"),
                None,
                Some(b"<T><TimeSegment><NumOfScans>x</NumOfScans></TimeSegment></T>"),
                None
            )
            .is_err()
        );
        assert_eq!(
            method_polarity(Some(
                b"&lt;ID&gt;ionPolarity&lt;/ID&gt;&lt;Value&gt;Both&lt;/Value&gt;"
            )),
            None
        );
    }

    #[test]
    fn a_worklist_lists_its_injections_and_login() {
        let (rows, login) = read_worklist(
            b"<W><WorklistInfo><Params><OperatorName> PC\\li </OperatorName></Params></WorklistInfo>\
              <JobData><ID>{0}</ID><SampleInfo><Name>S</Name><DataFileName>D:\\DATA\\S.d</DataFileName>\
              <AcqTime></AcqTime></SampleInfo></JobData></W>",
        )
        .unwrap();
        assert_eq!(login, "PC\\li");
        assert_eq!(rows[0].data_file.as_deref(), Some("S.d"));
        assert_eq!(
            (rows[0].id.as_deref(), rows[0].acquired.as_deref()),
            (Some("{0}"), None)
        );
        assert!(read_worklist(b"<cut").is_err());
    }
}
