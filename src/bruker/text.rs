use crate::bruker::jcamp::{line_bounds, lines, parse_stamp_parts, rtrim_hws, skip_hws};
use crate::bruker::types::{BrukerFileKind, ParsedBrukerFile, StringRole};
use crate::bruker::{bad, utf8};
use crate::error::{Kind, Result};

type Person = (usize, usize, StringRole);

pub(crate) fn parse_uxnmr_info(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = utf8(data, "uxnmr.info")?;
    let users = lines(data, 0).filter_map(|ln| {
        let line = &text[ln.start..ln.end];
        if line.starts_with([' ', '\t', '-']) {
            return None;
        }
        let colon = line.find(':')?;
        (line[..colon].trim_ascii() == "User").then(|| {
            let start = skip_hws(data, ln.start + colon + 1, ln.end);
            (start, rtrim_hws(data, start, ln.end), StringRole::User)
        })
    });
    Ok(ParsedBrukerFile::people(
        BrukerFileKind::UxnmrInfo,
        data,
        users,
    ))
}

fn xml_people(data: &[u8], from: usize, kind: BrukerFileKind) -> Result<ParsedBrukerFile> {
    let text = utf8(data, "XML file")?;
    let doc = roxmltree::Document::parse(&text[from..])
        .map_err(|e| bad(Kind::malformed(format!("invalid XML: {e}"))))?;
    let people: Vec<Person> = doc
        .descendants()
        .flat_map(|node| node.attributes())
        .filter(|attr| matches!(attr.name(), "creator" | "owner"))
        .map(|attr| {
            let value = attr.range_value();
            (from + value.start, from + value.end, StringRole::XmlPerson)
        })
        .collect();
    Ok(ParsedBrukerFile::people(kind, data, people))
}

pub(crate) fn parse_peaklist_xml(data: &[u8]) -> Result<ParsedBrukerFile> {
    xml_people(data, 0, BrukerFileKind::PeakListXml)
}

pub(crate) fn parse_vtc_pid_settings(data: &[u8]) -> Result<ParsedBrukerFile> {
    xml_people(data, line_bounds(data, 0).1, BrukerFileKind::VtcPidSettings)
}

fn stamped_logins(data: &[u8], text: &str, header: bool) -> Vec<Person> {
    let mut rows = lines(data, 0).filter(|ln| !data[ln.start..ln.end].trim_ascii().is_empty());
    if header {
        rows.next();
    }
    rows.filter_map(|ln| {
        let marker = skip_hws(data, ln.start, ln.end);
        if data[marker] != b'#' {
            return None;
        }
        let body_start = skip_hws(data, marker + 1, ln.end);
        let body_end = rtrim_hws(data, body_start, ln.end);
        let (_, login) = parse_stamp_parts(&text[body_start..body_end])?;
        Some((body_start + login, body_end, StringRole::LoginStamp))
    })
    .collect()
}

pub(crate) fn parse_region_list(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = utf8(data, "region list")?;
    let logins = stamped_logins(data, text, true);
    Ok(ParsedBrukerFile::people(
        BrukerFileKind::RegionList,
        data,
        logins,
    ))
}

pub(crate) fn parse_multiplet_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = utf8(data, "multiplet table")?;
    let logins = stamped_logins(data, text, false);
    Ok(ParsedBrukerFile::people(
        BrukerFileKind::MultipletTable,
        data,
        logins,
    ))
}

const EXPORT_KEYS: [&str; 6] = ["NAME", "USER", "DU", "DATPATH", "EXPNO", "PROCNO"];

fn keyed_export_users(line: &str, at: usize) -> Vec<Person> {
    if !line.contains('=') || !EXPORT_KEYS.iter().any(|k| line.contains(k)) {
        return Vec::new();
    }
    let bytes = line.as_bytes();
    let mut users = Vec::new();
    let mut cur = 0;
    while cur < bytes.len() {
        while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t' | b',') {
            cur += 1;
        }
        if cur >= bytes.len() {
            break;
        }
        let key_start = cur;
        while cur < bytes.len() && bytes[cur].is_ascii_alphanumeric() {
            cur += 1;
        }
        let key = &line[key_start..cur];
        if !EXPORT_KEYS.contains(&key) {
            return Vec::new();
        }
        cur = skip_hws(bytes, cur, bytes.len());
        if bytes.get(cur) != Some(&b'=') {
            return Vec::new();
        }
        let val_start = skip_hws(bytes, cur + 1, bytes.len());
        cur = export_value_end(line, val_start);
        if key == "USER" {
            let end = rtrim_hws(bytes, val_start, cur);
            users.push((at + val_start, at + end, StringRole::User));
        }
    }
    users
}

fn export_value_end(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b',' || bytes[i] == b'\t' {
            return i;
        }
        if bytes[i] == b' ' {
            let rest = line[i..].trim_start_matches(' ');
            if EXPORT_KEYS.iter().any(|kw| {
                rest.strip_prefix(kw)
                    .is_some_and(|after| after.trim_start_matches([' ', '\t']).starts_with('='))
            }) {
                return i;
            }
        }
        i += 1;
    }
    bytes.len()
}

fn keyed_table(data: &[u8], kind: BrukerFileKind, what: &str) -> Result<ParsedBrukerFile> {
    let text = utf8(data, what)?;
    let users: Vec<Person> = lines(data, 0)
        .flat_map(|ln| keyed_export_users(&text[ln.start..ln.end], ln.start))
        .collect();
    Ok(ParsedBrukerFile::people(kind, data, users))
}

pub(crate) fn parse_integrals_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    keyed_table(data, BrukerFileKind::IntegralsTable, "integrals table")
}

pub(crate) fn parse_peak_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    keyed_table(data, BrukerFileKind::PeakTable, "peak.txt")
}

pub(crate) fn parse_parm_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = utf8(data, "parm.txt")?;
    let users = lines(data, 0).filter_map(|ln| {
        let lead = skip_hws(data, ln.start, ln.end);
        let key_end = lead
            + data[lead..ln.end]
                .iter()
                .take_while(|c| !c.is_ascii_whitespace())
                .count();
        (&text[lead..key_end] == "USER").then(|| {
            let start = skip_hws(data, key_end, ln.end);
            (start, rtrim_hws(data, start, ln.end), StringRole::User)
        })
    });
    Ok(ParsedBrukerFile::people(
        BrukerFileKind::ParmTable,
        data,
        users,
    ))
}
