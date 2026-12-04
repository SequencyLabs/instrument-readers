//! Pure-Rust reader for Thermo Chromeleon 7 `SignHdr` `.raw` signal streams.
//!
//! Decodes `PtsLL2Df` second-difference varint blocks used by Chromeleon UV-Vis and detector channels, and reads
//! the sequences and injections a `.cmbx` export's `header.xml` lists.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use roxmltree::Node;
use sha2::{Digest, Sha256};

use crate::binary::{py_strip, read_f64_le, read_u64_le};
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat};
use crate::xml::{decode_xml, named_descendants, parse_strict};

pub(crate) const SIGNAL_TAG: &[u8; 8] = b"SignHdr\0";
const POINTS_TAG: &[u8; 8] = b"PtsLL2Df";

/// Extracts the channel name (such as `"UV_VIS_1"`) from a Chromeleon `SignHdr\0` buffer.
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

/// Decodes a single Chromeleon `SignHdr\0` signal file into `(minutes, values)`.
pub fn decode_signal(data: &[u8]) -> Result<(Vec<f64>, Vec<f64>)> {
    if !data.starts_with(SIGNAL_TAG) {
        return Err(InstrumentError::InvalidChromeleon(
            "missing SignHdr magic".to_owned(),
        ));
    }

    let mut minutes = Vec::new();
    let mut values = Vec::new();
    let mut at = 0usize;

    while at < data.len() {
        let tag = data
            .get(at..at.checked_add(8).ok_or_else(truncated)?)
            .ok_or_else(truncated)?;
        let size_u64 = read_u64_le(data, at + 8).ok_or_else(truncated)?;
        let size = usize::try_from(size_u64).map_err(|_| truncated())?;
        let step = size.max(16);
        let body_end = at.checked_add(size).ok_or_else(truncated)?;
        let next_at = at.checked_add(step).ok_or_else(truncated)?;
        if body_end > data.len() || body_end < at + 16 {
            return Err(truncated());
        }
        let body = &data[at + 16..body_end];
        at = next_at;

        if tag == SIGNAL_TAG {
            continue;
        }
        if tag != POINTS_TAG {
            let tag_str = String::from_utf8_lossy(tag);
            return Err(InstrumentError::InvalidChromeleon(format!(
                "unsupported block type {tag_str}"
            )));
        }

        let per_minute = read_f64_le(body, 0).ok_or_else(truncated)?;
        let per_unit = read_f64_le(body, 8).ok_or_else(truncated)?;
        if per_minute == 0.0 || !per_minute.is_finite() || per_unit == 0.0 || !per_unit.is_finite()
        {
            return Err(InstrumentError::InvalidChromeleon(
                "invalid PtsLL2Df scale factor".to_owned(),
            ));
        }

        let pairs = decode_varints(&body[16..])?;
        if pairs.is_empty() || !pairs.len().is_multiple_of(2) {
            return Err(InstrumentError::InvalidChromeleon(
                "PtsLL2Df block has unpaired times and values".to_owned(),
            ));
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
        return Err(InstrumentError::InvalidChromeleon(
            "signal contains no points".to_owned(),
        ));
    }

    Ok((minutes, values))
}

/// Parses a single Chromeleon `SignHdr\0` `.raw` file into an [`InstrumentReading`].
pub fn read_signal(data: &[u8]) -> Result<InstrumentReading> {
    let label = signal_name(data).unwrap_or_else(|| "Signal".to_owned());
    let (minutes, values) = decode_signal(data)?;
    let y_unit = unit_for_channel(&label).to_owned();
    let points = minutes.into_iter().zip(values).collect();

    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ChromeleonRaw,
        traces: vec![Trace {
            label,
            x_unit: "min".to_owned(),
            y_unit,
            points,
        }],
        ..InstrumentReading::default()
    })
}

/// Parses a bundle of Chromeleon `.raw` channel files, skipping unsupported auxiliary blocks
/// (such as `PtsLDiff` pump pressure or oven temperature streams) when readable UV channels exist.
pub fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let mut traces = Vec::new();
    let mut last_err: Option<InstrumentError> = None;

    for &(_, bytes) in files {
        if !bytes.starts_with(SIGNAL_TAG) {
            continue;
        }
        let label = signal_name(bytes).unwrap_or_else(|| "Signal".to_owned());
        match decode_signal(bytes) {
            Ok((minutes, values)) => {
                traces.push(Trace {
                    y_unit: unit_for_channel(&label).to_owned(),
                    label,
                    x_unit: "min".to_owned(),
                    points: minutes.into_iter().zip(values).collect(),
                });
            }
            Err(err) => {
                last_err = Some(err);
            }
        }
    }

    if traces.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            InstrumentError::InvalidChromeleon("bundle contains no Chromeleon signals".to_owned())
        }));
    }

    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ChromeleonRaw,
        traces,
        ..InstrumentReading::default()
    })
}

const ELEMENT: &str = "ChromeleonElement";
const DATA: &str = "Dionex.Chromeleon.Data.";
const ACQUIRED: [&str; 3] = ["Signal", "SpectralField", "MSRawItem"];
const INSTRUMENTS: [(&str, &str); 2] = [
    ("u3000", "Thermo UltiMate 3000"),
    ("tsq96a2212003", "Thermo TSQ 9610"),
];
const LOGIN: &[u8] = b"<UserName value=\"";

/// One injection a `header.xml` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ChromeleonInjection {
    /// The first 16 hex digits of the SHA-256 of `path`.
    pub id: String,
    /// The injection's Url after its host, such as `LC_Data/成品检测/20240322.seq/215.smp`.
    pub path: String,
    /// The name of the sequence that holds it.
    pub sequence: String,
    pub sample_name: String,
    /// Such as `Unknown`, `Blank` or `Standard`.
    pub injection_type: String,
    /// When its first acquired file was made, as `YYYY-MM-DD HH:MM:SS` on the lab's clock ([`made_at`]).
    pub acquired_at: Option<String>,
    /// The names of its acquired files' channels, such as `UV_VIS_1`.
    pub channels: Vec<String>,
    /// The zip member of each of its files.
    pub files: Vec<String>,
}

/// One sequence a `header.xml` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ChromeleonSequence {
    pub path: String,
    pub name: String,
    /// Its `.cmd` file's zip member.
    pub file: String,
    /// The names of its instrument methods.
    pub methods: Vec<String>,
}

/// What a `.cmbx` export's `header.xml` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ChromeleonHeader {
    /// The instrument PC: the host of the first Url.
    pub host: String,
    /// The instrument the host names, when we know it.
    pub instrument: Option<String>,
    /// What the channels say the instrument measured, when they say one thing: `gcms`, `hplc` or `gc`.
    pub technique: Option<String>,
    pub sequences: Vec<ChromeleonSequence>,
    pub injections: Vec<ChromeleonInjection>,
}

/// Reads the sequences and injections of a `header.xml`. Fails on a document that is not XML.
pub fn read_header(content: &[u8]) -> Result<ChromeleonHeader> {
    let text = decode_xml(content)
        .ok_or_else(|| InstrumentError::Xml("header.xml is not text".to_owned()))?;
    let doc = parse_strict(&text).map_err(|e| InstrumentError::Xml(e.to_string()))?;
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
        technique: technique(&injections).map(str::to_owned),
        host,
        sequences,
        injections,
    })
}

/// The logins a sequence file (`.cmd`) prints in the clear: whoever last processed each chromatogram.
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

/// When Chromeleon made a data file, from its id in the data vault such as `2024\\03\\22_0\\184907832.raw`: the
/// folder is the day, and the number the time on the PC's clock, to the millisecond. Gives `YYYY-MM-DD HH:MM:SS`, or
/// `None` for an id of another shape or a time that cannot be.
#[must_use]
pub fn made_at(vault_id: &str) -> Option<String> {
    let id = vault_id.strip_suffix('\n').unwrap_or(vault_id);
    let mut parts = id.split('\\');
    let (year, month, day, file) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let day = day
        .split_once('_')
        .map_or(Some(day), |(d, n)| digits(n).then_some(d))?;
    let (stem, extension) = file.split_once('.')?;
    let well_formed = parts.next().is_none()
        && [(year, 4), (month, 2), (day, 2), (stem, 9)]
            .iter()
            .all(|&(part, n)| part.len() == n && digits(part))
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
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (y >= 1 && (1..=days).contains(&d) && hour < 24 && minute < 60 && second < 60)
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

/// The technique every channel points to, when they point to one.
fn technique(injections: &[ChromeleonInjection]) -> Option<&'static str> {
    let mut found = BTreeSet::new();
    for channel in injections.iter().flat_map(|i| &i.channels) {
        let upper = channel.to_ascii_uppercase();
        let lone = upper.strip_suffix('\n').unwrap_or(&upper);
        let starts = |prefixes: &[&str]| prefixes.iter().any(|p| upper.starts_with(p));
        if starts(&["TIC", "MS_", "XIC"]) || lone == "TSQ" {
            found.insert("gcms");
        }
        if starts(&["UV_VIS", "PDA", "DAD"]) || lone == "3DFIELD" {
            found.insert("hplc");
        }
        if starts(&["FID", "TCD", "ECD", "NPD"]) {
            found.insert("gc");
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

/// The host of a `chrom://` Url and its path after the host.
fn url_parts(url: &str) -> (&str, &str) {
    let rest = url.strip_prefix("chrom://").unwrap_or(url);
    rest.split_once('/').unwrap_or((rest, ""))
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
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
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < body.len() {
        let mut byte = body[i];
        let negative = (byte & 0x40) != 0;
        let mut value = u64::from(byte & 0x3F);
        let mut shift = 6u32;
        i += 1;

        while (byte & 0x80) != 0 {
            if i >= body.len() || shift >= 64 {
                return Err(truncated());
            }
            byte = body[i];
            if shift == 62 && (byte & 0x7F) > 1 {
                return Err(InstrumentError::InvalidChromeleon(
                    "varint overflow in PtsLL2Df block".to_owned(),
                ));
            }
            value |= u64::from(byte & 0x7F) << shift;
            shift += 7;
            i += 1;
        }

        if negative && value == 0 {
            return Ok(out);
        }

        let signed = i64::try_from(value).map_err(|_| {
            InstrumentError::InvalidChromeleon("varint overflow in PtsLL2Df block".to_owned())
        })?;
        out.push(if negative { -signed } else { signed });
    }

    Err(InstrumentError::InvalidChromeleon(
        "PtsLL2Df block missing terminating negative zero".to_owned(),
    ))
}

fn truncated() -> InstrumentError {
    InstrumentError::InvalidChromeleon("signal cut short".to_owned())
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
        let h = read_header(HEADER.as_bytes()).unwrap();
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
        assert!(read_header(b"<cut").is_err());
    }

    #[test]
    fn a_vault_id_gives_a_time_that_can_be() {
        assert_eq!(
            made_at("2024\\02\\29\\235959000.raw").as_deref(),
            Some("2024-02-29 23:59:59")
        );
        assert_eq!(made_at("2023\\02\\29\\000000000.raw"), None);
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
