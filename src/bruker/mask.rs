use crate::bruker::jcamp::{self, is_number_token};
use crate::bruker::text;
use crate::bruker::types::{BrukerFileKind, ParsedBrukerFile};
use crate::error::Result;
use crate::span::MaskedField;

pub(crate) fn parse_file(path: &str, data: &[u8]) -> Result<ParsedBrukerFile> {
    let lower = path.to_ascii_lowercase();
    let after_bang = lower.rsplit('!').next().unwrap_or(&lower);
    let name = after_bang.rsplit('/').next().unwrap_or(after_bang);
    parse(name, data).map_err(|e| e.in_file(name.to_owned()))
}

fn parse(name: &str, data: &[u8]) -> Result<ParsedBrukerFile> {
    let unread = || Ok(ParsedBrukerFile::people(BrukerFileKind::Unread, data, []));
    if !data.is_empty() && crate::pattern!(regex::Regex, r"^(acqu|proc)\d*s?$").is_match(name) {
        return jcamp::parse_jcamp_file(data);
    }
    if data.is_empty()
        || BINARY.contains(&name)
        || data[..data.len().min(8192)].contains(&0)
        || name == "title"
    {
        return unread();
    }

    if [
        b"##TITLE=".as_slice(),
        b"##OWNER=",
        b"##$",
        b"$$ ",
        b"$$\n",
        b"$$\r\n",
    ]
    .iter()
    .any(|prefix| data.starts_with(prefix))
    {
        return jcamp::parse_jcamp_file(data);
    }

    let text_str = String::from_utf8_lossy(data);
    let text_str = text_str.as_ref();
    let head = &text_str[..text_str.floor_char_boundary(512)];
    let trimmed_start = text_str.trim_ascii_start();

    if matches!(name, "audita.txt" | "auditp.txt")
        || (text_str.starts_with('(') && head.contains(">,<"))
    {
        return jcamp::parse_standalone_audit(data);
    }

    if text_str.starts_with("CONFIGURATION INFORMATION") {
        return text::parse_uxnmr_info(data);
    }

    if text_str.starts_with("VTC_REG_PID_SET_CH") {
        return text::parse_vtc_pid_settings(data);
    }

    if head.contains("<PeakList") {
        return text::parse_peaklist_xml(data);
    }

    if head.contains("# TOPSPIN") {
        return text::parse_multiplet_table(data);
    }

    if trimmed_start.starts_with("Current data set:") {
        return text::parse_integrals_table(data);
    }

    if trimmed_start.starts_with("Current Data Parameters") || looks_like_parm_table(trimmed_start)
    {
        return text::parse_parm_table(data);
    }

    if looks_like_peak_or_integrals_header(trimmed_start) {
        if name == "peak.txt" || trimmed_start.contains(',') {
            return text::parse_peak_table(data);
        }
        return text::parse_integrals_table(data);
    }

    if looks_like_region_list(trimmed_start) {
        return text::parse_region_list(data);
    }

    match name {
        "uxnmr.info" => text::parse_uxnmr_info(data),
        "vtc_pid_settings" => text::parse_vtc_pid_settings(data),
        "peaklist.xml" => text::parse_peaklist_xml(data),
        "parm.txt" => text::parse_parm_table(data),
        "peak.txt" => text::parse_peak_table(data),
        "integrals.txt" => text::parse_integrals_table(data),
        "intrng" | "peakrng" => text::parse_region_list(data),
        "multiplet.txt"
        | "multiplethz.txt"
        | "daisymultiplet.txt"
        | "daisymultiplethz.txt"
        | "mol2ppm.txt" => text::parse_multiplet_table(data),
        _ => unread(),
    }
}

const BINARY: [&str; 6] = ["t1_disp", "t1elim", "t1peaks", "t1ints", "intgap", "int"];

#[must_use]
pub(crate) fn select_fields_to_mask(parsed: &ParsedBrukerFile) -> Vec<MaskedField> {
    parsed
        .strings()
        .filter(|s| s.role.is_personal() && s.start < s.end)
        .map(|s| MaskedField {
            start: s.start,
            end: s.end,
            encoding: s.encoding,
        })
        .collect()
}

fn looks_like_parm_table(s: &str) -> bool {
    let first = s.lines().next().unwrap_or("");
    (first.starts_with("NAME ") || first.starts_with("NAME\t")) && !first.contains('=')
}

fn looks_like_peak_or_integrals_header(s: &str) -> bool {
    let first = s.lines().next().unwrap_or("");
    first.contains('=')
        && ["NAME", "USER", "DU", "DATPATH"]
            .iter()
            .any(|k| first.contains(k))
}

fn looks_like_region_list(s: &str) -> bool {
    let first = s.lines().next().unwrap_or("").trim_ascii();
    let mut toks = first.split_ascii_whitespace();
    let Some(head) = toks.next() else {
        return false;
    };
    matches!(head, "A" | "P" | "H")
        && toks
            .take_while(|t| !t.starts_with('#'))
            .all(is_number_token)
}
