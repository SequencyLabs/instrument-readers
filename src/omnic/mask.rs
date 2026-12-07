//! By-field masking selection for Thermo Nicolet OMNIC (`.spa`) spectra.
//!
//! Uses a closed allowlist of known Thermo OMNIC factory strings, history templates, status lines,
//! report-table templates, and commercial IR reference libraries. Every non-allowlisted string,
//! lab-typed field, user-library hit, filesystem path, and GBK/non-ASCII run is selected for
//! in-place masking by `written::Cleaner`.

use std::collections::HashSet;

use regex::bytes::Regex;

use crate::omnic::types::{ParsedSpa, StringRole};
use crate::written::pattern;

/// Known commercial reference IR spectral libraries bundled with Thermo OMNIC.
/// Any `SEARCHTABLE` hit whose library is not in this set (such as `"User"` or a lab-named
/// library) has both its compound name and library name masked.
const KNOWN_IR_LIBRARIES: &[&str] = &[
    "Aldrich Condensed Phase Sample Library",
    "Aldrich Vapor Phase Sample Library",
    "Georgia State Crime Lab Sample Library",
    "HR Aldrich Alcohols and Phenols",
    "HR Aldrich Aldehydes and Ketones",
    "HR Aldrich Dyes, Indicators, Nitro and Azo Compounds",
    "HR Aldrich Esters, Lactones, and Anhydrides",
    "HR Aldrich Hydrocarbons",
    "HR Aldrich Organometallic, Inorganic, Silanes, Boranes, and Deuterated Compounds",
    "HR Aldrich Phosphorous and Sulfur Compounds",
    "HR Aldrich Solvents",
    "HR Nicolet Sampler Library",
    "Hummel Polymer Sample Library",
    "Sigma Biological Sample Library",
];

const KNOWN_EXPERIMENT_NAMES: &[&[u8]] = &[
    b"Smart iTX - Diamond",
    b"Smart OMNI-Transmission Accessory",
    b"Transmission",
];

const KNOWN_EXPERIMENT_DESCRIPTIONS: &[&[u8]] = &[
    b"Smart iTX  Accessory with Diamond Crystal",
    b"This is the default experiment file for the Smart OMNI-Transmission Accessory",
    b"This is the default experiment file.",
];

const KNOWN_ACCESSORY_NAMES: &[&[u8]] = &[b"Smart iTX", b"Smart OMNI-Transmission", b"ATR"];

const KNOWN_RTF_WORDS: &[&[u8]] = &[
    b"ansi",
    b"cell",
    b"cellx",
    b"deff",
    b"deflang",
    b"f",
    b"fcharset",
    b"fonttbl",
    b"froman",
    b"fs",
    b"intbl",
    b"line",
    b"par",
    b"pard",
    b"plain",
    b"row",
    b"rtf",
    b"tab",
    b"trgaph",
    b"trhdr",
    b"trowd",
    b"tx",
];

/// One byte span in an OMNIC `.spa` file selected for in-place masking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub personal: bool,
}

/// Selects every byte span to mask in a parsed OMNIC `.spa` file.
#[must_use]
pub fn select_fields_to_mask(data: &[u8], doc: &ParsedSpa) -> Vec<MaskedField> {
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut push = |start: usize, end: usize, personal: bool| {
        if start < end && end <= data.len() && seen.insert((start, end)) {
            out.push(MaskedField {
                start,
                end,
                personal,
            });
        }
    };

    for sf in &doc.strings {
        let slice = &data[sf.start..sf.end];
        match sf.role {
            StringRole::Title | StringRole::Comment | StringRole::ExperimentPath => {
                push(sf.start, sf.end, false);
            }
            StringRole::History => {
                select_history_spans(slice, sf.start, &mut |a, z| push(a, z, false));
            }
            StringRole::PeakLabel => {
                if !is_numeric_ascii(slice) {
                    push(sf.start, sf.end, false);
                }
            }
            StringRole::ExperimentName => {
                if !KNOWN_EXPERIMENT_NAMES.contains(&slice) {
                    push(sf.start, sf.end, false);
                }
            }
            StringRole::ExperimentDescription => {
                if !KNOWN_EXPERIMENT_DESCRIPTIONS.contains(&slice) {
                    push(sf.start, sf.end, false);
                }
            }
            StringRole::AccessoryName => {
                if !KNOWN_ACCESSORY_NAMES.contains(&slice) {
                    push(sf.start, sf.end, false);
                }
            }
            StringRole::SystemStatusText => {
                select_system_status_text_spans(slice, sf.start, &mut |a, z| push(a, z, false));
            }
            StringRole::SystemStatusRtf => {
                select_rtf_spans(
                    slice,
                    sf.start,
                    false,
                    is_known_status_rtf_segment,
                    &mut |a, z| push(a, z, false),
                );
            }
            StringRole::PeakTableText => {
                select_plain_table_spans(slice, sf.start, false, &mut |a, z| push(a, z, false));
            }
            StringRole::SearchTableText => {
                select_plain_table_spans(slice, sf.start, true, &mut |a, z| push(a, z, false));
            }
            StringRole::PeakTableRtf => {
                select_rtf_spans(
                    slice,
                    sf.start,
                    false,
                    is_known_table_rtf_segment,
                    &mut |a, z| push(a, z, false),
                );
            }
            StringRole::SearchTableRtf => {
                select_rtf_spans(
                    slice,
                    sf.start,
                    true,
                    is_known_table_rtf_segment,
                    &mut |a, z| push(a, z, false),
                );
            }
            StringRole::TableName => {}
        }
    }

    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}

fn is_numeric_ascii(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b' '))
}

fn is_gbk_trail(b: u8) -> bool {
    (0x40..=0xFE).contains(&b) && b != 0x7F
}

fn trim_ws_bounds(slice: &[u8], base: usize) -> Option<(usize, usize)> {
    let start = slice.iter().position(|b| !matches!(b, b' ' | b'\t'))?;
    let end = slice
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t'))
        .map_or(start, |i| i + 1);
    (start < end).then_some((base + start, base + end))
}

fn is_known_ir_library(lib: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(lib) else {
        return false;
    };
    KNOWN_IR_LIBRARIES.contains(&s.trim())
}

fn is_known_history_line(trimmed: &[u8]) -> bool {
    let re = pattern!(
        Regex,
        r"(?-u)^(?:Collect Sample|Collect Background|Atmospheric suppression applied|Resolution:\s*[0-9.]+ from [0-9.]+ to [0-9.]+|Validation wheel:\s*[0-9.]+|Attenuation screen wheel:\s*(?:None|[0-9.]+)|Sample compartment:\s*(?:Main|Auxiliary|Right|Left)|(?:Final|Data) format:\s*(?:%Transmittance|Absorbance|%Reflectance|Log\(1/R\)|Kubelka-Munk|Single Beam)|Smooth (?:points|width):\s*[0-9.]+|(?:Background collected|Converted to (?:%T|absorbance|%R) y-axis units|Smooth|Title changed) on (?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\s+\d{1,2} \d{2}:\d{2}:\d{2} \d{4}(?: \(GMT[+-]\d{1,2}:\d{2}\))?)$"
    );
    re.is_match(trimmed)
}

fn is_known_system_status_line(trimmed: &[u8]) -> bool {
    let re = pattern!(
        Regex,
        r"(?-u)^(?:SYSTEM STATUS|Instrument Status\s+(?:Pass|Fail|Warning|Disabled)(?:\s+Date Tested:\s+(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun), (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) \d{2} \d{4})?|(?:Scheduled Maintenance|System Suitability|Performance Verification)\s+(?:Disabled|Enabled|Pass|Fail|Warning))$"
    );
    re.is_match(trimmed)
}

fn is_known_status_rtf_segment(trimmed: &[u8]) -> bool {
    let re = pattern!(
        Regex,
        r"(?-u)^(?:Arial;|SYSTEM STATUS|Instrument Status|Pass|Fail|Warning|Disabled|Enabled|Date Tested:|Scheduled Maintenance|System Suitability|Performance Verification|(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun), (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) \d{2} \d{4})$"
    );
    re.is_match(trimmed)
}

fn is_known_table_plain_line(trimmed: &[u8]) -> bool {
    let re = pattern!(
        Regex,
        r"(?-u)^(?:FIND PEAKS:|SEARCH:|Region:\s*[0-9.\-+\s]+|Regions searched:\s*[0-9.\-+\s]+|Absolute threshold:\s*[0-9.\-+]+|Sensitivity:\s*[0-9.\-+]+|Peak list:|No peaks were found\.|Position:\s*[0-9.\-+]+\s+Intensity:\s*[0-9.\-+]+|[0-9.\-+]+\s+[0-9.\-+]+|Search type:\s*Correlation|Hit List:|Index\s+Match\s+Compound [Nn]ame\s+Library(?: [Nn]ame)?|(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\s+\d{1,2} \d{2}:\d{2}:\d{2} \d{4}(?: \(GMT[+-]\d{1,2}:\d{2}\))?)$"
    );
    re.is_match(trimmed)
}

fn is_known_table_rtf_segment(trimmed: &[u8]) -> bool {
    let re = pattern!(
        Regex,
        r"(?-u)^(?:Times New Roman;|Arial;|FIND PEAKS:|SEARCH:|Region:\s*[0-9.\-+\s]+|Regions searched:\s*[0-9.\-+\s]+|Absolute threshold:\s*[0-9.\-+]+|Sensitivity:\s*[0-9.\-+]+|Peak list:|Position|Intensity|No peaks were found\.|Search type:\s*Correlation|Hit List:|Index|Match|Compound [Nn]ame|Library(?: [Nn]ame)?|[0-9.\-+\s]+|(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\s+\d{1,2} \d{2}:\d{2}:\d{2} \d{4}(?: \(GMT[+-]\d{1,2}:\d{2}\))?)$"
    );
    re.is_match(trimmed)
}

fn select_system_status_text_spans(slice: &[u8], base: usize, emit: &mut impl FnMut(usize, usize)) {
    let mut pos = 0;
    while pos < slice.len() {
        let rel_end = slice[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(slice.len() - pos);
        let mut line_end = pos + rel_end;
        if line_end > pos && slice[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        let line = &slice[pos..line_end];
        if let Some((a, z)) = trim_ws_bounds(line, base + pos) {
            let trimmed = &slice[(a - base)..(z - base)];
            if !is_known_system_status_line(trimmed) {
                emit(a, z);
            }
        }
        pos = (pos + rel_end + 1).min(slice.len());
    }
}

fn select_history_spans(slice: &[u8], base: usize, emit: &mut impl FnMut(usize, usize)) {
    let mut pos = 0;
    while pos < slice.len() {
        let rel_end = slice[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(slice.len() - pos);
        let mut line_end = pos + rel_end;
        if line_end > pos && slice[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        let line = &slice[pos..line_end];
        if let Some((a, z)) = trim_ws_bounds(line, base + pos) {
            let trimmed = &slice[(a - base)..(z - base)];
            let mut handled_kv = false;
            for prefix in [
                &b"Previous Title:"[..],
                &b"Background file:"[..],
                &b"Bench Serial Number:"[..],
            ] {
                if let Some(rest) = trimmed.strip_prefix(prefix) {
                    handled_kv = true;
                    if let Some((va, vz)) = trim_ws_bounds(rest, a + prefix.len()) {
                        emit(va, vz);
                    }
                }
            }
            if !handled_kv && !is_known_history_line(trimmed) {
                emit(a, z);
            }
        }
        pos = (pos + rel_end + 1).min(slice.len());
    }
}

fn select_plain_table_spans(
    slice: &[u8],
    base: usize,
    is_search_table: bool,
    emit: &mut impl FnMut(usize, usize),
) {
    let mut pos = 0;
    while pos < slice.len() {
        let rel_end = slice[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(slice.len() - pos);
        let mut line_end = pos + rel_end;
        if line_end > pos && slice[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        let line = &slice[pos..line_end];
        if let Some((a, z)) = trim_ws_bounds(line, base + pos) {
            let trimmed = &slice[(a - base)..(z - base)];
            if let Some(rest) = trimmed.strip_prefix(b"Spectrum:") {
                if let Some((va, vz)) = trim_ws_bounds(rest, a + b"Spectrum:".len()) {
                    emit(va, vz);
                }
            } else if is_search_table && handle_search_table_plain_row(line, base + pos, emit) {
            } else if !is_known_table_plain_line(trimmed) {
                emit(a, z);
            }
        }
        pos = (pos + rel_end + 1).min(slice.len());
    }
}

fn handle_search_table_plain_row(
    line: &[u8],
    line_base: usize,
    emit: &mut impl FnMut(usize, usize),
) -> bool {
    let mut cols: Vec<(usize, usize)> = Vec::new();
    let mut cstart = 0;
    for (i, &ch) in line.iter().enumerate() {
        if ch == b'\t' {
            cols.push((cstart, i));
            cstart = i + 1;
        }
    }
    cols.push((cstart, line.len()));
    if cols.len() == 6
        && cols[0].0 == cols[0].1
        && cols[1].0 == cols[1].1
        && is_numeric_ascii(&line[cols[2].0..cols[2].1])
        && is_numeric_ascii(&line[cols[3].0..cols[3].1])
    {
        let compound = &line[cols[4].0..cols[4].1];
        let lib = &line[cols[5].0..cols[5].1];
        if let Some((a, z)) = trim_ws_bounds(compound, line_base + cols[4].0) {
            emit(a, z);
        }
        if !is_known_ir_library(lib)
            && let Some((a, z)) = trim_ws_bounds(lib, line_base + cols[5].0)
        {
            emit(a, z);
        }
        return true;
    }
    false
}

/// Walks an OMNIC RTF stream, preserving only known RTF control words, exact commercial
/// `SEARCHTABLE` library names, and allowlisted vendor text segments. Every `SEARCHTABLE`
/// compound-name cell is masked so no lab-typed or notebook-style code can ship. Any unknown
/// RTF control word (including its signed decimal parameter, such as `\u20013` or `\uc0`),
/// non-ASCII/GBK run (always consuming full 2-byte GBK sequences), `Spectrum:` value,
/// non-allowlisted library name, or unexpected text is selected for masking.
fn select_rtf_spans(
    slice: &[u8],
    base: usize,
    is_search_table: bool,
    is_known_segment: fn(&[u8]) -> bool,
    emit: &mut impl FnMut(usize, usize),
) {
    let mut allowed_cells: Vec<(usize, usize)> = Vec::new();
    let mut masked_cells: Vec<(usize, usize)> = Vec::new();
    if is_search_table {
        let mut row_from = 0;
        while let Some(row_rel) = memchr::memmem::find(&slice[row_from..], b"\\row") {
            let row_end = row_from + row_rel;
            let row = &slice[row_from..row_end];
            let mut cells: Vec<(usize, usize)> = Vec::new();
            let mut p = 0;
            while let Some(cell_rel) = memchr::memmem::find(&row[p..], b"\\pard\\intbl {") {
                let val_start = p + cell_rel + b"\\pard\\intbl {".len();
                if let Some(close) = row[val_start..].iter().position(|&b| b == b'}') {
                    cells.push((row_from + val_start, row_from + val_start + close));
                    p = val_start + close + 1;
                } else {
                    break;
                }
            }
            if cells.len() == 4
                && is_numeric_ascii(&slice[cells[0].0..cells[0].1])
                && is_numeric_ascii(&slice[cells[1].0..cells[1].1])
            {
                masked_cells.push(cells[2]);
                if is_known_ir_library(&slice[cells[3].0..cells[3].1]) {
                    allowed_cells.push(cells[3]);
                }
            }
            row_from = row_end + 4;
        }
    }

    let mut i = 0;
    while i < slice.len() {
        match slice[i] {
            b'{' | b'}' | b'\r' | b'\n' => {
                i += 1;
            }
            b'\\' => {
                let word_start = i + 1;
                let mut j = word_start;
                while j < slice.len() && slice[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let word = &slice[word_start..j];
                if !word.is_empty() && KNOWN_RTF_WORDS.contains(&word) {
                    if j < slice.len() && slice[j] == b'-' {
                        j += 1;
                    }
                    while j < slice.len() && slice[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j < slice.len() && slice[j] == b' ' {
                        j += 1;
                    }
                    i = j;
                } else if !word.is_empty() {
                    if j < slice.len() && slice[j] == b'-' {
                        j += 1;
                    }
                    while j < slice.len() && slice[j].is_ascii_digit() {
                        j += 1;
                    }
                    emit(base + word_start, base + j);
                    i = j;
                } else {
                    i += 1;
                }
            }
            _ => {
                let seg_start = i;
                while i < slice.len() {
                    let b = slice[i];
                    if matches!(b, b'{' | b'}' | b'\r' | b'\n' | b'\\') {
                        break;
                    }
                    if (0x81..=0xFE).contains(&b)
                        && i + 1 < slice.len()
                        && is_gbk_trail(slice[i + 1])
                    {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                let seg = &slice[seg_start..i];
                if let Some((a, z)) = trim_ws_bounds(seg, base + seg_start) {
                    let rel_a = a - base;
                    let rel_z = z - base;
                    if allowed_cells
                        .iter()
                        .any(|&(ca, cz)| ca <= rel_a && rel_z <= cz)
                    {
                        continue;
                    }
                    if masked_cells
                        .iter()
                        .any(|&(ca, cz)| ca <= rel_a && rel_z <= cz)
                    {
                        emit(a, z);
                        continue;
                    }
                    let trimmed = &slice[rel_a..rel_z];
                    if let Some(rest) = trimmed.strip_prefix(b"Spectrum:") {
                        if let Some((va, vz)) = trim_ws_bounds(rest, a + b"Spectrum:".len()) {
                            emit(va, vz);
                        }
                    } else if !is_known_segment(trimmed) {
                        emit(a, z);
                    }
                }
            }
        }
    }
}
