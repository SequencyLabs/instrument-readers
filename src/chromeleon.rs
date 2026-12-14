use std::collections::BTreeSet;
use std::fmt::Write as _;

use roxmltree::Node;
use sha2::{Digest, Sha256};

use crate::binary::{
    civil_from_days, days_from_civil, is_ascii_digits, py_strip, read_f64_le, read_u64_le,
};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat};
use crate::xml::{decode_xml, named_descendants, parse_strict};

pub(crate) const SIGNAL_TAG: &[u8; 8] = b"SignHdr\0";
const POINTS_TAG: &[u8; 8] = b"PtsLL2Df";

#[must_use]
pub fn signal_name(data: &[u8]) -> Option<String> {
    if !data.starts_with(SIGNAL_TAG) {
        return None;
    }
    let body = data.get(16..)?;
    let name_len = *body.get(14)? as usize;
    let raw = body.get(15..15usize.checked_add(name_len)?)?;
    let name = crate::binary::latin_1(raw);
    let trimmed = name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn decode_signal(data: &[u8]) -> Result<(Vec<f64>, Vec<f64>)> {
    if !data.starts_with(SIGNAL_TAG) {
        return Err(bad(Kind::malformed("bad SignHdr magic")));
    }

    let mut minutes = Vec::new();
    let mut values = Vec::new();
    let mut at = 0usize;

    while let Some(rest) = data.get(at..).filter(|rest| !rest.is_empty()) {
        let (Some(tag), Some(size)) = (rest.first_chunk::<8>(), read_u64_le(rest, 8)) else {
            return Err(truncated(at, 16, rest.len()));
        };
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        if size > rest.len() {
            return Err(truncated(at, size, rest.len()));
        }
        if size < 16 {
            return Err(bad(Kind::malformed(format!(
                "block size {size} is smaller than its 16-byte header"
            )))
            .at(at));
        }
        let body = &rest[16..size];
        let start = at;
        at += size;

        if tag == SIGNAL_TAG {
            continue;
        }
        if tag != POINTS_TAG {
            return Err(bad(Kind::unsupported(format!(
                "block type {}",
                String::from_utf8_lossy(tag)
            )))
            .at(start));
        }

        let (Some(per_minute), Some(per_unit)) = (read_f64_le(body, 0), read_f64_le(body, 8))
        else {
            return Err(truncated(start + 16, 16, body.len()));
        };
        if per_minute == 0.0 || !per_minute.is_finite() || per_unit == 0.0 || !per_unit.is_finite()
        {
            return Err(bad(Kind::malformed(format!(
                "PtsLL2Df scale factors {per_minute} and {per_unit}"
            ))));
        }

        let pairs = decode_varints(&body[16..])?;
        if pairs.is_empty() || !pairs.len().is_multiple_of(2) {
            return Err(bad(Kind::malformed(format!(
                "PtsLL2Df block has {} values, not time and value pairs",
                pairs.len()
            ))));
        }

        let (pair_chunks, _) = pairs.as_chunks::<2>();
        if let Some((&[t0, v0], rest)) = pair_chunks.split_first() {
            let mut t_acc = t0;
            let mut v_acc = v0;
            let mut t_step = 0i64;
            let mut v_step = 0i64;
            minutes.push((t_acc as f64) / per_minute);
            values.push((v_acc as f64) / per_unit);
            for &[dt, dv] in rest {
                t_step = t_step.wrapping_add(dt);
                t_acc = t_acc.wrapping_add(t_step);
                v_step = v_step.wrapping_add(dv);
                v_acc = v_acc.wrapping_add(v_step);
                minutes.push((t_acc as f64) / per_minute);
                values.push((v_acc as f64) / per_unit);
            }
        }
    }

    if minutes.is_empty() {
        return Err(bad(Kind::malformed("signal contains no points")));
    }

    Ok((minutes, values))
}

pub(crate) fn read_signal(data: &[u8]) -> Result<InstrumentReading> {
    Ok(reading(vec![signal_trace(data)?]))
}

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let mut traces = Vec::new();
    let mut last_err = None;
    for &(_, bytes) in files.iter().filter(|(_, b)| b.starts_with(SIGNAL_TAG)) {
        match signal_trace(bytes) {
            Ok(trace) => traces.push(trace),
            Err(err) => last_err = Some(err),
        }
    }
    if traces.is_empty() {
        return Err(last_err.unwrap_or_else(|| bad(Kind::missing("SignHdr signal file"))));
    }
    Ok(reading(traces))
}

fn signal_trace(data: &[u8]) -> Result<Trace> {
    let label = signal_name(data).unwrap_or_else(|| "Signal".to_owned());
    let (minutes, values) = decode_signal(data)?;
    Ok(Trace {
        y_unit: unit_for_channel(&label).to_owned(),
        label,
        x_unit: "min".to_owned(),
        points: minutes.into_iter().zip(values).collect(),
        ..Trace::default()
    })
}

fn reading(traces: Vec<Trace>) -> InstrumentReading {
    InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ChromeleonRaw,
        traces,
        ..InstrumentReading::default()
    }
}

const ELEMENT: &str = "ChromeleonElement";
const DATA: &str = "Dionex.Chromeleon.Data.";
const ACQUIRED: [&str; 3] = ["Signal", "SpectralField", "MSRawItem"];
const INSTRUMENTS: [(&str, &str); 2] = [
    ("u3000", "Thermo UltiMate 3000"),
    ("tsq96a2212003", "Thermo TSQ 9610"),
];
const LOGIN: &[u8] = b"<UserName value=\"";

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ChromeleonInjection {
    pub id: String,
    pub path: String,
    pub sequence: String,
    pub sample_name: String,
    pub injection_type: String,
    pub acquired_at: Option<String>,
    pub channels: Vec<String>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ChromeleonSequence {
    pub path: String,
    pub name: String,
    pub file: String,
    pub methods: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ChromeleonHeader {
    pub host: String,
    pub instrument: Option<String>,
    pub technique: Option<String>,
    pub sequences: Vec<ChromeleonSequence>,
    pub injections: Vec<ChromeleonInjection>,
}

pub fn parse_header(content: &[u8]) -> Result<ChromeleonHeader> {
    let format = VendorFormat::ChromeleonRaw;
    let text = decode_xml(content)
        .ok_or_else(|| Error::invalid(format, crate::Kind::malformed("header.xml is not text")))?;
    let doc = parse_strict(&text, format)?;
    let elements: Vec<Node<'_, '_>> = named_descendants(doc.root_element(), ELEMENT).collect();
    let host = elements
        .iter()
        .find_map(|e| e.attribute("Url").filter(|u| !u.is_empty()))
        .map_or("", |url| url_parts(url).0)
        .to_owned();
    let mut sequences = Vec::new();
    let mut injections = Vec::new();
    for s in elements.iter().filter(|s| kind(**s) == "Sequence") {
        let name = attribute(*s, "Name");
        sequences.push(ChromeleonSequence {
            path: url_parts(attribute(*s, "Url")).1.to_owned(),
            name: name.to_owned(),
            file: attribute(*s, "Filename").to_owned(),
            methods: children(*s)
                .filter(|m| kind(*m) == "InstrumentMethod")
                .map(|m| attribute(m, "Name").to_owned())
                .collect(),
        });
        injections.extend(
            children(*s)
                .filter(|e| kind(*e) == "Injection")
                .map(|e| injection(e, name)),
        );
    }
    let lower = host.to_lowercase();
    Ok(ChromeleonHeader {
        instrument: INSTRUMENTS
            .iter()
            .find(|(h, _)| *h == lower)
            .map(|(_, name)| (*name).to_owned()),
        technique: technique(&injections).map(|t| t.as_str().to_owned()),
        host,
        sequences,
        injections,
    })
}

#[must_use]
pub fn logins(cmd: &[u8]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = cmd;
    while let Some(at) = memchr::memmem::find(rest, LOGIN) {
        let value = &rest[at + LOGIN.len()..];
        let Some(end) = value.iter().position(|&b| b == b'"') else {
            break;
        };
        found.insert(String::from_utf8_lossy(&value[..end]).into_owned());
        rest = &value[end + 1..];
    }
    found
}

#[must_use]
pub(crate) fn made_at(vault_id: &str) -> Option<String> {
    let id = vault_id.strip_suffix('\n').unwrap_or(vault_id);
    let mut parts = id.split('\\');
    let (year, month, day, file) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let day = day.split_once('_').map_or(Some(day), |(d, n)| {
        is_ascii_digits(n.as_bytes()).then_some(d)
    })?;
    let (stem, extension) = file.split_once('.')?;
    let well_formed = parts.next().is_none()
        && [(year, 4), (month, 2), (day, 2), (stem, 9)]
            .iter()
            .all(|&(part, n)| part.len() == n && is_ascii_digits(part.as_bytes()))
        && !extension.is_empty()
        && extension.chars().all(|c| c.is_alphanumeric() || c == '_');
    if !well_formed {
        return None;
    }
    let number = |s: &str| s.parse::<u32>().ok();
    let (y, m, d) = (number(year)?, number(month)?, number(day)?);
    let (hour, minute, second) = (
        number(&stem[..2])?,
        number(&stem[2..4])?,
        number(&stem[4..6])?,
    );
    (y >= 1
        && civil_from_days(days_from_civil(i64::from(y), i64::from(m), i64::from(d)))
            == (i64::from(y), m, d)
        && hour < 24
        && minute < 60
        && second < 60)
        .then(|| format!("{year}-{month}-{day} {hour:02}:{minute:02}:{second:02}"))
}

fn injection(e: Node<'_, '_>, sequence: &str) -> ChromeleonInjection {
    let acquired: Vec<Node<'_, '_>> = children(e)
        .filter(|c| ACQUIRED.contains(&kind(*c)))
        .collect();
    let path = url_parts(attribute(e, "Url")).1.to_owned();
    let mut id = String::with_capacity(16);
    for byte in &Sha256::digest(path.as_bytes())[..8] {
        let _ = write!(id, "{byte:02x}");
    }
    ChromeleonInjection {
        id,
        sequence: sequence.to_owned(),
        sample_name: py_strip(attribute(e, "Name")).to_owned(),
        injection_type: attribute(e, "InjectionType").to_owned(),
        acquired_at: acquired
            .iter()
            .filter_map(|c| c.attribute("RawDataFileId").and_then(made_at))
            .min(),
        channels: acquired
            .iter()
            .map(|c| attribute(*c, "Name").to_owned())
            .collect(),
        files: children(e)
            .filter_map(|c| c.attribute("RawDataFilename").filter(|f| !f.is_empty()))
            .map(str::to_owned)
            .collect(),
        path,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Separation {
    Gcms,
    Hplc,
    Gc,
}

impl Separation {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Gcms => "gcms",
            Self::Hplc => "hplc",
            Self::Gc => "gc",
        }
    }
}

fn technique(injections: &[ChromeleonInjection]) -> Option<Separation> {
    let mut found = BTreeSet::new();
    for channel in injections.iter().flat_map(|i| &i.channels) {
        let upper = channel.to_ascii_uppercase();
        let lone = upper.strip_suffix('\n').unwrap_or(&upper);
        let starts = |prefixes: &[&str]| prefixes.iter().any(|p| upper.starts_with(p));
        if starts(&["TIC", "MS_", "XIC"]) || lone == "TSQ" {
            found.insert(Separation::Gcms);
        }
        if starts(&["UV_VIS", "PDA", "DAD"]) || lone == "3DFIELD" {
            found.insert(Separation::Hplc);
        }
        if starts(&["FID", "TCD", "ECD", "NPD"]) {
            found.insert(Separation::Gc);
        }
    }
    let one = found.pop_first();
    one.filter(|_| found.is_empty())
}

fn children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.attribute(name).unwrap_or("")
}

fn kind<'a>(node: Node<'a, '_>) -> &'a str {
    let item = attribute(node, "ItemType");
    item.strip_prefix(DATA).unwrap_or(item)
}

fn url_parts(url: &str) -> (&str, &str) {
    let rest = url.strip_prefix("chrom://").unwrap_or(url);
    rest.split_once('/').unwrap_or((rest, ""))
}

fn unit_for_channel(label: &str) -> &'static str {
    let upper = label.to_ascii_uppercase();
    if upper.starts_with("UV") || upper.starts_with("DAD") || upper.starts_with("VWD") {
        "mAU"
    } else if upper.contains("TEMP") {
        "C"
    } else if upper.contains("PRESSURE") {
        "bar"
    } else {
        "intensity"
    }
}

fn decode_varints(body: &[u8]) -> Result<Vec<i64>> {
    let overflow = || bad(Kind::malformed("varint overflow in PtsLL2Df block"));
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < body.len() {
        let mut byte = body[i];
        let negative = (byte & 0x40) != 0;
        let mut value = u64::from(byte & 0x3F);
        let mut shift = 6u32;
        i += 1;

        while (byte & 0x80) != 0 {
            byte = *body.get(i).ok_or_else(|| {
                bad(Kind::malformed(
                    "varint runs past the end of its PtsLL2Df block",
                ))
            })?;
            if shift > 62 || (shift == 62 && (byte & 0x7F) > 1) {
                return Err(overflow());
            }
            value |= u64::from(byte & 0x7F) << shift;
            shift += 7;
            i += 1;
        }

        if negative && value == 0 {
            return Ok(out);
        }

        let signed = i64::try_from(value).map_err(|_| overflow())?;
        out.push(if negative { -signed } else { signed });
    }

    Err(bad(Kind::missing("PtsLL2Df terminating negative zero")))
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::ChromeleonRaw, kind)
}

fn truncated(at: usize, need: usize, have: usize) -> Error {
    bad(Kind::Truncated { need, have }).at(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "\u{feff}<?xml version=\"1.0\"?><H><ChromeleonElement Url=\"chrom://U3000/LC\">\
        <ChromeleonElement Name=\"S\" Url=\"chrom://U3000/LC/S.seq\" Filename=\"S.cmd\" \
          ItemType=\"Dionex.Chromeleon.Data.Sequence\">\
          <ChromeleonElement Name=\"M\" ItemType=\"Dionex.Chromeleon.Data.InstrumentMethod\"/>\
          <ChromeleonElement Name=\" 样品 \" Url=\"chrom://U3000/LC/S.seq/1.smp\" InjectionType=\"Blank\" \
            ItemType=\"Dionex.Chromeleon.Data.Injection\">\
            <ChromeleonElement Name=\"UV_VIS_1\" ItemType=\"Dionex.Chromeleon.Data.Signal\" \
              RawDataFileId=\"2024\\03\\22_0\\184907832.raw\" RawDataFilename=\"3_184907832.raw\"/>\
            <ChromeleonElement Name=\"Audit\" ItemType=\"Dionex.Chromeleon.Data.AuditTrail\" \
              RawDataFileId=\"2024\\03\\22_0\\184529989.raw\" RawDataFilename=\"4_184529989.raw\"/>\
          </ChromeleonElement></ChromeleonElement></ChromeleonElement></H>";

    #[test]
    fn a_header_lists_its_sequences_and_injections() {
        let h = parse_header(HEADER.as_bytes()).unwrap();
        assert_eq!(h.host, "U3000");
        assert_eq!(h.instrument.as_deref(), Some("Thermo UltiMate 3000"));
        assert_eq!(h.technique.as_deref(), Some("hplc"));
        assert_eq!(h.sequences[0].methods, ["M"]);
        let i = &h.injections[0];
        assert_eq!(
            (i.path.as_str(), i.sample_name.as_str()),
            ("LC/S.seq/1.smp", "样品")
        );
        assert_eq!(i.id.len(), 16);
        assert_eq!(i.acquired_at.as_deref(), Some("2024-03-22 18:49:07"));
        assert_eq!(i.channels, ["UV_VIS_1"]);
        assert_eq!(i.files, ["3_184907832.raw", "4_184529989.raw"]);
        assert!(parse_header(b"<cut").is_err());
    }

    #[test]
    fn a_vault_id_gives_a_time_that_can_be() {
        assert_eq!(
            made_at("2024\\02\\29\\235959000.raw").as_deref(),
            Some("2024-02-29 23:59:59")
        );
        for bad in [
            "2023\\02\\29\\000000000.raw",
            "2024\\03",
            "2024\\03\\22_x\\184907832.raw",
            "2024\\03\\22\\184907832",
            "2024\\03\\22\\184907832.",
            "2024\\03\\22\\184907832.raw\\x",
            "0000\\01\\01\\000000000.raw",
            "2024\\03\\22\\186007832.raw",
            "2024\\03\\22\\185960832.raw",
        ] {
            assert_eq!(made_at(bad), None, "{bad}");
        }
        assert_eq!(
            made_at("2024\\03\\22_1\\184907832.raw\n").as_deref(),
            Some("2024-03-22 18:49:07")
        );
        assert_eq!(made_at("2024\\03\\22\\240000000.raw"), None);
        assert_eq!(made_at("2024\\03\\22\\18490783.raw"), None);
        assert_eq!(
            made_at("２０２４\\０３\\２２\\１８４９０７８３２.raw"),
            None
        );
    }

    #[test]
    fn a_sequence_file_names_its_logins() {
        let found =
            logins(b"<UserName value=\"zhang\"/><UserName value=\"li\"/><UserName value=\"cut");
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["li", "zhang"]);
    }
}
