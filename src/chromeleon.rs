use std::collections::BTreeSet;
use std::fmt::Write as _;

use roxmltree::Node;
use sha2::{Digest, Sha256};

use crate::binary::{
    civil_from_days, days_from_civil, file_name, is_ascii_digits, py_strip, read_f64_le,
    read_u64_le,
};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat};
use crate::xml::{decode_xml, named_descendants, parse_strict};

pub(crate) const SIGNAL_TAG: &[u8; 8] = b"SignHdr\0";
const POINTS_TAG: &[u8; 8] = b"PtsLL2Df";

fn signal_name(data: &[u8]) -> Option<String> {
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
    if let Some((_, header)) = files
        .iter()
        .find(|(path, _)| file_name(path).eq_ignore_ascii_case("header.xml"))
    {
        return read_header(header, files);
    }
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

pub(crate) fn read_signal_head(head: &[u8]) -> Result<InstrumentReading> {
    Ok(reading(vec![channel(head)]))
}

fn channel(data: &[u8]) -> Trace {
    let label = signal_name(data).unwrap_or_else(|| "Signal".to_owned());
    Trace {
        y_unit: unit_for_channel(&label).to_owned(),
        label,
        x_unit: "min".to_owned(),
        ..Trace::default()
    }
}

fn signal_trace(data: &[u8]) -> Result<Trace> {
    let (minutes, values) = decode_signal(data)?;
    Ok(Trace {
        points: minutes.into_iter().zip(values).collect(),
        ..channel(data)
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

pub(crate) fn read_header(content: &[u8], files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let format = VendorFormat::ChromeleonRaw;
    let text = decode_xml(content)
        .ok_or_else(|| Error::invalid(format, crate::Kind::malformed("header.xml is not text")))?;
    let doc = parse_strict(&text, format)?;
    let elements: Vec<Node<'_, '_>> = named_descendants(doc.root_element(), ELEMENT).collect();
    let host = elements
        .iter()
        .find_map(|e| e.attribute("Url").filter(|u| !u.is_empty()))
        .map_or("", |url| url_parts(url).0)
        .to_lowercase();
    let mut logins = BTreeSet::new();
    let runs: Vec<InstrumentReading> = elements
        .iter()
        .filter(|s| kind(**s) == "Sequence")
        .map(|&s| {
            let file = attribute(s, "Filename");
            if let Some((_, cmd)) = files.iter().find(|(path, _)| *path == file) {
                logins.extend(self::logins(cmd));
            }
            InstrumentReading {
                vendor_format: format,
                id: Some(attribute(s, "Name").to_owned()),
                data_file: Some(url_parts(attribute(s, "Url")).1.to_owned()),
                files: children(s)
                    .filter(|m| kind(*m) == "InstrumentMethod")
                    .map(|m| attribute(m, "Name").to_owned())
                    .collect(),
                runs: children(s)
                    .filter(|e| kind(*e) == "Injection")
                    .map(injection)
                    .collect(),
                ..InstrumentReading::default()
            }
        })
        .collect();
    Ok(InstrumentReading {
        technique: technique(runs.iter().flat_map(|s| &s.runs)),
        vendor_format: format,
        instrument: INSTRUMENTS
            .iter()
            .find(|(h, _)| *h == host)
            .map(|(_, name)| (*name).to_owned()),
        logins: logins.into_iter().collect(),
        runs,
        ..InstrumentReading::default()
    })
}

fn logins(cmd: &[u8]) -> BTreeSet<String> {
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

fn injection(e: Node<'_, '_>) -> InstrumentReading {
    let acquired: Vec<Node<'_, '_>> = children(e)
        .filter(|c| ACQUIRED.contains(&kind(*c)))
        .collect();
    let path = url_parts(attribute(e, "Url")).1.to_owned();
    let mut id = String::with_capacity(16);
    for byte in &Sha256::digest(path.as_bytes())[..8] {
        let _ = write!(id, "{byte:02x}");
    }
    let present = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    InstrumentReading {
        vendor_format: VendorFormat::ChromeleonRaw,
        acquired_at: acquired
            .iter()
            .filter_map(|c| c.attribute("RawDataFileId").and_then(made_at))
            .min(),
        sample_name: present(py_strip(attribute(e, "Name"))),
        traces: acquired
            .iter()
            .map(|c| Trace {
                label: attribute(*c, "Name").to_owned(),
                ..Trace::default()
            })
            .collect(),
        id: Some(id),
        data_file: Some(path),
        sample_type: present(attribute(e, "InjectionType")),
        files: children(e)
            .filter_map(|c| c.attribute("RawDataFilename").filter(|f| !f.is_empty()))
            .map(str::to_owned)
            .collect(),
        ..InstrumentReading::default()
    }
}

fn technique<'a>(injections: impl Iterator<Item = &'a InstrumentReading>) -> Technique {
    let mut found = Vec::new();
    for channel in injections.flat_map(|i| &i.traces).map(|t| &t.label) {
        let upper = channel.to_ascii_uppercase();
        let lone = upper.strip_suffix('\n').unwrap_or(&upper);
        let starts = |prefixes: &[&str]| prefixes.iter().any(|p| upper.starts_with(p));
        if starts(&["TIC", "MS_", "XIC"]) || lone == "TSQ" {
            found.push(Technique::GcMs);
        }
        if starts(&["UV_VIS", "PDA", "DAD"]) || lone == "3DFIELD" {
            found.push(Technique::Hplc);
        }
        if starts(&["FID", "TCD", "ECD", "NPD"]) {
            found.push(Technique::Gc);
        }
    }
    match found.split_first() {
        Some((&one, rest)) if rest.iter().all(|&t| t == one) => one,
        _ => Technique::Unknown,
    }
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
        let cmd = br#"<UserName value="alice" />"#;
        let h = read_header(
            HEADER.as_bytes(),
            &[("S.cmd", cmd), ("T.cmd", b"<UserName value=\"bob\" />")],
        )
        .unwrap();
        assert_eq!(h.instrument.as_deref(), Some("Thermo UltiMate 3000"));
        assert_eq!(h.technique, Technique::Hplc);
        assert_eq!(h.logins, ["alice"]);
        let s = &h.runs[0];
        assert_eq!(
            (s.id.as_deref(), s.files.as_slice()),
            (Some("S"), &["M".to_owned()][..])
        );
        let i = &s.runs[0];
        assert_eq!(
            (
                i.data_file.as_deref(),
                i.sample_name.as_deref(),
                i.sample_type.as_deref()
            ),
            (Some("LC/S.seq/1.smp"), Some("样品"), Some("Blank"))
        );
        assert_eq!(i.id.as_ref().map(String::len), Some(16));
        assert_eq!(i.acquired_at.as_deref(), Some("2024-03-22 18:49:07"));
        assert_eq!(
            i.traces
                .iter()
                .map(|t| t.label.as_str())
                .collect::<Vec<_>>(),
            ["UV_VIS_1"]
        );
        assert_eq!(i.files, ["3_184907832.raw", "4_184529989.raw"]);
        assert!(read_header(b"<cut", &[]).is_err());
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
