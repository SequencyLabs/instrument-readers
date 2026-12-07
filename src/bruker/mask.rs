//! Top-level byte-complete dispatcher and by-field selector for Bruker TopSpin non-signal files.

use crate::bruker::binary;
use crate::bruker::constants;
use crate::bruker::jcamp::{self, is_filesystem_path, is_masked_placeholder, is_number_token};
use crate::bruker::text;
use crate::bruker::types::{
    BrukerFileKind, ParsedBrukerFile, SpanBuilder, StringRole, verify_byte_coverage,
};
use crate::error::{InstrumentError, Result};

/// One byte span selected for in-place by-field masking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub personal: bool,
    pub role: StringRole,
}

/// Parses any Bruker TopSpin non-signal file byte for byte, refusing unknown formats,
/// unknown keys, unverified pulse programs, invalid UTF-8, or trailing bytes.
pub fn parse_file(path: &str, data: &[u8]) -> Result<ParsedBrukerFile> {
    let parsed = parse_file_inner(path, data)?;
    verify_byte_coverage(data.len(), &parsed.spans)?;
    Ok(parsed)
}

fn parse_file_inner(path: &str, data: &[u8]) -> Result<ParsedBrukerFile> {
    if data.is_empty() {
        return Ok(ParsedBrukerFile {
            kind: BrukerFileKind::Empty,
            spans: Vec::new(),
            strings: Vec::new(),
        });
    }

    let lower = path.to_ascii_lowercase();
    let after_bang = lower.rsplit('!').next().unwrap_or(&lower);
    let name = after_bang.rsplit('/').next().unwrap_or(after_bang);

    match name {
        "t1_disp" => return binary::parse_t1_disp(data),
        "t1elim" => return binary::parse_t1_elim(data),
        "t1peaks" => return binary::parse_t1_records(data, BrukerFileKind::BinaryT1Peaks),
        "t1ints" => return binary::parse_t1_records(data, BrukerFileKind::BinaryT1Ints),
        "intgap" => return binary::parse_intgap(data),
        "int" => return binary::parse_int(data),
        _ => {}
    }

    if data[..data.len().min(8192)].contains(&0) {
        return Err(InstrumentError::InvalidBruker(format!(
            "unrecognized binary Bruker file '{name}'"
        )));
    }

    if name == "title" {
        return text::parse_title(data);
    }

    if constants::is_vendor_constant(data) {
        let mut b = SpanBuilder::new(data);
        b.emit_string(data.len(), StringRole::VendorConstant)?;
        return b.finish(BrukerFileKind::VendorConstant);
    }

    let text_str = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker(format!("Bruker text file '{name}' is not valid UTF-8"))
    })?;
    let head = &text_str[..text_str.floor_char_boundary(512)];
    let trimmed_start = text_str.trim_ascii_start();

    if text_str.starts_with("##TITLE=")
        || text_str.starts_with("##OWNER=")
        || text_str.starts_with("##$")
        || text_str.starts_with("$$ ")
        || text_str.starts_with("$$\n")
        || text_str.starts_with("$$\r\n")
    {
        return jcamp::parse_jcamp_file(data);
    }

    if matches!(name, "audita.txt" | "auditp.txt")
        || (text_str.starts_with('(') && head.contains(">,<"))
    {
        return jcamp::parse_standalone_audit(data);
    }

    if text_str.starts_with("# ") && looks_like_cpp_linemarker(text_str) {
        return text::parse_precompiled_pp(data);
    }

    if name == "auditc.txt"
        || (text_str.starts_with("TITLE=") && text_str.trim_ascii_end().ends_with("TITLE_END"))
    {
        return text::parse_audit_comment(data);
    }

    if head.contains("EDIT_PAR COMMAND FILE") {
        return text::parse_edit_par(data);
    }

    if text_str.starts_with("CONFIGURATION INFORMATION") {
        return text::parse_uxnmr_info(data);
    }

    if text_str.starts_with("VTC_REG_PID_SET_CH") {
        return text::parse_vtc_pid_settings(data);
    }

    if name == "shimvalues"
        || head.contains("#$$PROBEIDENTIFIER=")
        || head.contains("# Active Shim Gradients")
    {
        return text::parse_shimvalues(data);
    }

    if name == "topshimreport" || head.contains("New TopShim run:") {
        return text::parse_topshimreport(data);
    }

    if trimmed_start.starts_with("<TRX ") {
        return text::parse_adcinfo_xml(data);
    }

    if head.contains("<PeakList") {
        return text::parse_peaklist_xml(data);
    }

    if text_str.starts_with("#!Portfolio ")
        || name == "portf"
        || name.ends_with(".por")
        || looks_like_portfolio(text_str)
    {
        return text::parse_portfolio(data);
    }

    if text_str.starts_with("label list:") {
        return text::parse_precom_output(data);
    }

    if text_str.starts_with("Water Content:") {
        return text::parse_water_content(data);
    }

    if text_str.starts_with("st manipulate ") || name.ends_with(".stc") {
        return text::parse_shape_tool_cmd(data);
    }

    if text_str.starts_with("SIMFIT RESULTS") || text_str.starts_with("Dataset :") {
        return text::parse_simfit_text(data, BrukerFileKind::SimfitReport);
    }

    if text_str.starts_with("Start\n") || text_str.starts_with("Start\r\n") {
        return text::parse_simfit_text(data, BrukerFileKind::SimfitParams);
    }

    if trimmed_start.starts_with("Region ")
        || trimmed_start.starts_with("Peak ") && head.contains(" ppm")
    {
        return text::parse_simfit_text(data, BrukerFileKind::SimfitSummary);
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

    if is_projection_name(name) || looks_like_projection(trimmed_start) {
        return text::parse_projection(data);
    }

    if name.ends_with(".prop") || looks_like_properties(text_str) {
        return text::parse_properties(data);
    }

    if looks_like_freq_list(trimmed_start) {
        return text::parse_freq_list(data);
    }

    if looks_like_region_list(trimmed_start) {
        return text::parse_region_list(data);
    }

    if looks_like_numeric_list(text_str) {
        let kind = match name {
            "t1elim.txt" => BrukerFileKind::T1ElimText,
            "t1ints.txt" | "t1peaks.txt" => BrukerFileKind::T1TableText,
            _ => BrukerFileKind::NumericList,
        };
        return text::parse_numeric_list(data, kind);
    }

    Err(InstrumentError::InvalidBruker(format!(
        "unrecognized Bruker TopSpin file '{name}'"
    )))
}

/// Selects every string field whose semantic role requires masking.
#[must_use]
pub fn select_fields_to_mask(parsed: &ParsedBrukerFile) -> Vec<MaskedField> {
    parsed
        .strings
        .iter()
        .filter(|s| s.role.is_masked() && s.start < s.end)
        .map(|s| MaskedField {
            start: s.start,
            end: s.end,
            personal: s.role.is_personal(),
            role: s.role,
        })
        .collect()
}

fn looks_like_portfolio(s: &str) -> bool {
    let mut lines = s.lines().map(str::trim_ascii).filter(|l| !l.is_empty());
    let Some(first) = lines.next() else {
        return false;
    };
    let Some(second) = lines.next() else {
        return false;
    };
    let mut first_toks = first.split_ascii_whitespace();
    let Some(count) = first_toks.next() else {
        return false;
    };
    is_number_token(count) && second.starts_with('"')
}

fn looks_like_cpp_linemarker(s: &str) -> bool {
    let first = s.lines().next().unwrap_or("");
    let Some(rest) = first.strip_prefix("# ") else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && rest[digits..].starts_with(" \"")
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

fn is_projection_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 7
        && b[0] == b'f'
        && b[1].is_ascii_digit()
        && &b[2..6] == b"proj"
        && matches!(b[6], b'n' | b'p')
}

fn looks_like_projection(s: &str) -> bool {
    let first = s.lines().next().unwrap_or("").trim_ascii();
    let toks: Vec<&str> = first.split_ascii_whitespace().collect();
    toks.len() >= 4
        && (is_filesystem_path(toks[0]) || is_masked_placeholder(toks[0]))
        && toks[toks.len() - 3..].iter().all(|t| is_number_token(t))
}

fn looks_like_properties(s: &str) -> bool {
    let mut saw_kv = false;
    for line in s.lines() {
        let t = line.trim_ascii();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let Some((k, v)) = t.split_once('=') else {
            return false;
        };
        let k = k.trim_ascii();
        let v = v.trim_ascii();
        if k.is_empty()
            || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || !(is_number_token(v) || matches!(v, "true" | "false"))
        {
            return false;
        }
        saw_kv = true;
    }
    saw_kv
}

fn looks_like_freq_list(s: &str) -> bool {
    let first = s.lines().next().unwrap_or("").trim_ascii();
    let toks: Vec<&str> = first.split_ascii_whitespace().collect();
    toks.len() == 2 && toks[0] == "O" && is_number_token(toks[1])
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

fn looks_like_numeric_list(s: &str) -> bool {
    let mut saw_num = false;
    for line in s.lines() {
        for tok in line.split_ascii_whitespace() {
            if !is_number_token(tok) {
                return false;
            }
            saw_num = true;
        }
    }
    saw_num
}
