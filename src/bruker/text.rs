//! Byte-complete parsers for non-JCAMP Bruker TopSpin text files.

use crate::bruker::constants::{
    self, SHIM_COIL_NAMES, VENDOR_NUCLEI, VENDOR_PULPROGS, VENDOR_SOLVENTS, in_closed_set,
};
use crate::bruker::jcamp::{
    is_filesystem_path, is_jcamp_date, is_jcamp_time, is_masked_placeholder, is_number_token,
    is_valid_version_tail, line_bounds, parse_stamp_parts, rtrim_hws, skip_hws,
};
use crate::bruker::types::{BrukerFileKind, ParsedBrukerFile, SpanBuilder, StringRole};
use crate::error::{InstrumentError, Result};

/// Parses a Bruker `title` file. Every non-empty line is lab text (`SampleTitle`). In a `title` that is not UTF-8, each
/// line past ASCII is tagged with the encoding `Encoding::detect` finds for that line alone, as in a JCAMP-DX file.
pub fn parse_title(data: &[u8]) -> Result<ParsedBrukerFile> {
    let mut b = SpanBuilder::new(data);
    b.set_foreign(std::str::from_utf8(data).is_err());
    let mut pos = 0usize;
    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        b.emit_string(le, StringRole::SampleTitle)?;
        b.emit_whitespace(np)?;
        pos = np;
    }
    b.finish(BrukerFileKind::Title)
}

/// Parses a Bruker `auditc.txt` file (`TITLE=<free text>TITLE_END`).
pub fn parse_audit_comment(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("auditc.txt is not valid UTF-8".to_owned()))?;
    let trimmed = text.trim_end_matches(['\r', '\n', ' ', '\t']);
    if !trimmed.starts_with("TITLE=") || !trimmed.ends_with("TITLE_END") || trimmed.len() < 15 {
        return Err(InstrumentError::InvalidBruker(
            "auditc.txt does not match TITLE=...TITLE_END".to_owned(),
        ));
    }
    let body_start = "TITLE=".len();
    let body_end = trimmed.len() - "TITLE_END".len();
    let mut b = SpanBuilder::new(data);
    b.emit_fixed(b"TITLE=")?;
    let mut pos = body_start;
    while pos < body_end {
        let rel_nl = data[pos..body_end]
            .iter()
            .position(|&c| c == b'\n' || c == b'\r');
        let le = rel_nl.map_or(body_end, |r| pos + r);
        b.emit_string(le, StringRole::SampleTitle)?;
        let next = if le < body_end {
            if data[le] == b'\r' && le + 1 < body_end && data[le + 1] == b'\n' {
                le + 2
            } else {
                le + 1
            }
        } else {
            body_end
        };
        b.emit_whitespace(next)?;
        pos = next;
    }
    b.emit_fixed(b"TITLE_END")?;
    b.emit_whitespace(data.len())?;
    b.finish(BrukerFileKind::AuditComment)
}

/// Parses a preprocessed Bruker pulse program (`pulseprogram.precomp`, `pulseprogram`,
/// `stanprogram*`): every `# <line> "<path>" [flags]` linemarker path is typed (`Path`, unless
/// `<built-in>` or `<command-line>`), and the normalized pulse-program body must match the
/// SHA-256 allowlist of verified Bruker pulse programs (`PRECOMP_BODY_SHA256`).
pub fn parse_precompiled_pp(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("pulseprogram.precomp is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut normalized = Vec::with_capacity(data.len());
    let mut pos = 0usize;
    let mut saw_linemarker = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        if let Some((num_end, q_start, q_end)) = parse_cpp_linemarker(line) {
            saw_linemarker = true;
            let path = &line[q_start..q_end];
            b.emit_fixed(b"# ")?;
            b.emit_number(pos + num_end)?;
            b.emit_fixed(b" \"")?;
            if matches!(path, "<built-in>" | "<command-line>") {
                b.emit_fixed(path.as_bytes())?;
                normalized.extend_from_slice(&data[pos..np]);
            } else {
                b.emit_string(pos + q_end, StringRole::Path)?;
                normalized.extend_from_slice(&data[pos..pos + q_start]);
                normalized.extend_from_slice(b"<PATH>");
                normalized.extend_from_slice(&data[pos + q_end..np]);
            }
            b.emit_fixed(b"\"")?;
            let mut cur = pos + q_end + 1;
            while cur < le {
                let ws = skip_hws(data, cur, le);
                b.emit_whitespace(ws)?;
                cur = ws;
                if cur >= le {
                    break;
                }
                let flag_end = cur
                    + data[cur..le]
                        .iter()
                        .take_while(|c| !c.is_ascii_whitespace())
                        .count();
                b.emit_number(flag_end)?;
                cur = flag_end;
            }
            b.emit_whitespace(np)?;
        } else {
            b.emit_string(le, StringRole::VendorConstant)?;
            b.emit_whitespace(np)?;
            normalized.extend_from_slice(&data[pos..np]);
        }
        pos = np;
    }

    if !saw_linemarker {
        return Err(InstrumentError::InvalidBruker(
            "precompiled pulse program has no preprocessor linemarkers".to_owned(),
        ));
    }
    if !constants::is_verified_precomp_body(&normalized) {
        return Err(InstrumentError::InvalidBruker(
            "unverified or lab-edited pulse program body".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::PrecompiledPulseProgram)
}

fn parse_cpp_linemarker(line: &str) -> Option<(usize, usize, usize)> {
    let rest = line.strip_prefix("# ")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let after_num = &rest[digits..];
    if !after_num.starts_with(" \"") {
        return None;
    }
    let num_end = 2 + digits;
    let q_start = num_end + 2;
    let close_rel = line[q_start..].find('"')?;
    let q_end = q_start + close_rel;
    let tail = &line[q_end + 1..];
    if !tail
        .split_ascii_whitespace()
        .all(|tok| matches!(tok, "1" | "2" | "3" | "4"))
    {
        return None;
    }
    Some((num_end, q_start, q_end))
}

/// Parses a Bruker `EDIT_PAR COMMAND FILE` (`format.temp`, `format.ased`, `plot_acqu.form`).
pub fn parse_edit_par(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("EDIT_PAR file is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_header = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if !saw_header && trimmed.starts_with('#') && is_known_edit_par_banner_comment(trimmed) {
            let lead = skip_hws(data, pos, le);
            let end = rtrim_hws(data, lead, le);
            b.emit_whitespace(lead)?;
            let hashes_end = lead + data[lead..end].iter().take_while(|&&c| c == b'#').count();
            b.emit_rule_chars(hashes_end, b"#")?;
            let body_start = skip_hws(data, hashes_end, end);
            b.emit_whitespace(body_start)?;
            let body = &text[body_start..end];
            if body.is_empty() {
                b.emit_whitespace(np)?;
            } else if body.bytes().all(|c| c == b'*') {
                b.emit_rule_chars(end, b"*")?;
                b.emit_whitespace(np)?;
            } else if let Some(years) = body.strip_prefix("Copyright (c) ") {
                b.emit_fixed(b"Copyright (c) ")?;
                let _ = years;
                b.emit_rule_chars(end, b"0123456789-")?;
                b.emit_whitespace(np)?;
            } else {
                let lit: &[u8] = match body {
                    "$Source:$" => b"$Source:$",
                    "$Id:$" => b"$Id:$",
                    "BRUKER BioSpin GmbH" => b"BRUKER BioSpin GmbH",
                    "D-76287 Rheinstetten, Germany" => b"D-76287 Rheinstetten, Germany",
                    "All Rights Reserved" => b"All Rights Reserved",
                    _ => {
                        return Err(InstrumentError::InvalidBruker(format!(
                            "unexpected EDIT_PAR banner comment at byte {pos}"
                        )));
                    }
                };
                b.emit_fixed(lit)?;
                b.emit_whitespace(np)?;
            }
            pos = np;
            continue;
        }
        if trimmed == "EDIT_PAR COMMAND FILE" {
            saw_header = true;
            let lead = skip_hws(data, pos, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"EDIT_PAR COMMAND FILE")?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if !saw_header {
            return Err(InstrumentError::InvalidBruker(format!(
                "expected EDIT_PAR COMMAND FILE before byte {pos}"
            )));
        }
        let kw = trimmed.split_ascii_whitespace().next().unwrap_or("");
        if !matches!(
            kw,
            "DI_MODE"
                | "ED_ENTRY"
                | "ORDER"
                | "HEADER"
                | "NAME"
                | "T_NAME"
                | "TYPE"
                | "CLASS"
                | "SUBRANGE"
                | "REL"
                | "INV_REL"
                | "UNIT"
                | "FORMAT"
                | "TEXT"
                | "NONEDIT"
                | "PP_TYPE"
                | "EPSILON"
                | "TRANGE"
                | "CONDITIONAL:"
                | "EXCLUDED:"
                | "END"
        ) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unknown EDIT_PAR directive '{kw}' at byte {pos}"
            )));
        }
        let lead = skip_hws(data, pos, le);
        let kw_end = lead + kw.len();
        let val_start = skip_hws(data, kw_end, le);
        let val_end = rtrim_hws(data, val_start, le);
        let val = &text[val_start..val_end];
        b.emit_whitespace(lead)?;
        b.emit_fixed(kw.as_bytes())?;
        b.emit_whitespace(val_start)?;
        match kw {
            "NAME" | "T_NAME" => {
                if !is_valid_edit_par_value(kw, val) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "invalid EDIT_PAR value for '{kw}' at byte {val_start}"
                    )));
                }
                b.emit_string(val_end, StringRole::LabIdentifier)?;
            }
            "REL" | "INV_REL" => {
                if !is_valid_edit_par_value(kw, val) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "invalid EDIT_PAR value for '{kw}' at byte {val_start}"
                    )));
                }
                b.emit_fixed(b"\"")?;
                b.emit_string(val_end - 1, StringRole::LabIdentifier)?;
                b.emit_fixed(b"\"")?;
            }
            "TEXT" => {
                let Some(inner) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "invalid EDIT_PAR TEXT value at byte {val_start}"
                    )));
                };
                if is_known_edit_par_vendor_text(inner) {
                    b.emit_string(val_end, StringRole::VendorParam)?;
                } else if is_lab_edit_par_formula_text(inner) {
                    b.emit_fixed(b"\"")?;
                    b.emit_string(val_end - 1, StringRole::LabIdentifier)?;
                    b.emit_fixed(b"\"")?;
                } else {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "invalid EDIT_PAR TEXT value at byte {val_start}"
                    )));
                }
            }
            _ => {
                if !is_valid_edit_par_value(kw, val) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "invalid EDIT_PAR value for '{kw}' at byte {val_start}"
                    )));
                }
                if val_start < val_end {
                    b.emit_string(val_end, StringRole::VendorParam)?;
                }
            }
        }
        b.emit_whitespace(np)?;
        pos = np;
    }

    if !saw_header {
        return Err(InstrumentError::InvalidBruker(
            "missing EDIT_PAR COMMAND FILE header".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::EditPar)
}

fn is_known_edit_par_banner_comment(line: &str) -> bool {
    let body = line.trim_start_matches('#').trim_ascii();
    if body.is_empty() || body.bytes().all(|b| b == b'*') {
        return true;
    }
    matches!(
        body,
        "$Source:$"
            | "$Id:$"
            | "BRUKER BioSpin GmbH"
            | "D-76287 Rheinstetten, Germany"
            | "All Rights Reserved"
    ) || body.starts_with("Copyright (c) ")
        && body
            .trim_start_matches("Copyright (c) ")
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-'))
}

fn is_valid_edit_par_value(kw: &str, val: &str) -> bool {
    match kw {
        "DI_MODE" => matches!(val, "LONG" | "SHORT" | "STD"),
        "ED_ENTRY" => matches!(val, "ACQU" | "PROC" | "ACQUM" | "PROCM"),
        "ORDER" => matches!(val, "FILE" | "ALPHA"),
        "CLASS" => matches!(val, "ACQU" | "PROC"),
        "PP_TYPE" => val == "PP_STRING",
        "EPSILON" => is_number_token(val),
        "SUBRANGE" | "TRANGE" => {
            let toks: Vec<&str> = val.split_ascii_whitespace().collect();
            toks.len() == 2 && toks.iter().all(|t| is_number_token(t))
        }
        "TYPE" => matches!(
            val,
            "I" | "R" | "S" | "F" | "D" | "R32" | "R64" | "I32" | "I16" | "CHR"
        ),
        "END" => val.is_empty(),
        "NONEDIT" => val.is_empty() || is_number_token(val),
        "NAME" | "T_NAME" => {
            !val.is_empty()
                && val.len() <= 32
                && val
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'[' | b']'))
        }
        "UNIT" => matches!(
            val,
            "\"%\""
                | "\"Hz\""
                | "\"W\""
                | "\"dB\""
                | "\"h\""
                | "\"no\""
                | "\"ppm\""
                | "\"sec\""
                | "\"usec\""
                | "\"MHz\""
                | "\"K\""
        ),
        "FORMAT" => val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .is_some_and(|inner| {
                let mut parts = inner.split_ascii_whitespace();
                let Some(fmt) = parts.next() else {
                    return false;
                };
                let valid_fmt = fmt.starts_with('%')
                    && fmt[1..].bytes().all(|b| {
                        b.is_ascii_digit()
                            || matches!(b, b'.' | b'-' | b'+' | b'd' | b'f' | b'g' | b'l' | b's')
                    });
                let valid_unit = match parts.next() {
                    None => true,
                    Some(u) => {
                        parts.next().is_none()
                            && matches!(
                                u,
                                "%" | "-dBW"
                                    | "Hz"
                                    | "K"
                                    | "MHz"
                                    | "W"
                                    | "dB"
                                    | "h"
                                    | "ppm"
                                    | "sec"
                                    | "usec"
                            )
                    }
                };
                valid_fmt && valid_unit
            }),
        "REL" | "INV_REL" => val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .is_some_and(|inner| {
                is_masked_placeholder(inner)
                    || (!inner.is_empty()
                        && inner.contains('=')
                        && inner.bytes().all(|b| {
                            b.is_ascii_alphanumeric()
                                || matches!(
                                    b,
                                    b'_' | b'['
                                        | b']'
                                        | b'('
                                        | b')'
                                        | b'='
                                        | b'+'
                                        | b'-'
                                        | b'*'
                                        | b'/'
                                        | b'<'
                                        | b'>'
                                        | b'.'
                                        | b','
                                        | b';'
                                        | b' '
                                )
                        }))
            }),
        "HEADER" => matches!(
            val,
            "\"====== GRADIENT CHANNEL =====\""
                | "\"====== General ======\""
                | "\"======== CHANNEL f1 ========\""
                | "\"======== CHANNEL f2 ========\""
                | "\"======== CHANNEL f3 ========\""
                | "\"======== F1 INDIRECT DIMENSION ========\""
                | "\"======== F2 INDIRECT DIMENSION ========\""
                | "\"F2 - Acquisition Parameters\""
                | "\"F1 - Acquisition Parameters\""
        ),
        "TEXT" => val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .is_some_and(|inner| {
                is_known_edit_par_vendor_text(inner) || is_lab_edit_par_formula_text(inner)
            }),
        _ => false,
    }
}

fn is_lab_edit_par_formula_text(s: &str) -> bool {
    let t = s.trim_ascii();
    if is_masked_placeholder(t) {
        return true;
    }
    if t.starts_with("DELTA")
        || t.starts_with("TAU=")
        || t.starts_with("cnst")
        || t.starts_with("d11=")
        || t.starts_with("p0=")
        || t.starts_with("p2=")
        || t.starts_with("F1CNT =")
    {
        return t.contains('=')
            && t.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(
                        b,
                        b'_' | b'(' | b')' | b'=' | b'+' | b'-' | b'*' | b'/' | b'.' | b',' | b' '
                    )
            });
    }
    if t.starts_with("SPARSELIST[") || t.starts_with("vd_list[") {
        return t.ends_with("... }")
            && t.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'_' | b'[' | b']' | b'=' | b'{' | b'}' | b'.' | b' ')
            });
    }
    false
}

fn is_known_edit_par_vendor_text(s: &str) -> bool {
    let t = s.trim_ascii();
    if t.is_empty() {
        return true;
    }
    if let Some(rest) = t
        .strip_prefix("power PLW")
        .or_else(|| t.strip_prefix("power PL"))
        .or_else(|| t.strip_prefix("power SPW"))
        .or_else(|| t.strip_prefix("shaped pulse power SPW"))
        .or_else(|| t.strip_prefix("file name for SP"))
        .or_else(|| t.strip_prefix("offset frequency for SP"))
        .or_else(|| t.strip_prefix("phase alignment of freq. offset in SP"))
        .or_else(|| t.strip_prefix("pulse "))
    {
        let tail = rest
            .strip_suffix(" in dB")
            .or_else(|| rest.strip_suffix(" in -dBW"))
            .unwrap_or(rest)
            .trim_ascii();
        return !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit());
    }
    let norm: String = t.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        norm.as_str(),
        "-10%"
            | "-13.17% (spoil)"
            | "-17.13% (spoil)"
            | "-5%"
            | "0W"
            | "1 * n"
            | "1 * n, total number of scans: NS * TD0"
            | "1+alpha"
            | "1-100% for diffusion encoding gradient"
            | "1-100%"
            | "1-alpha"
            | "1/(1 * SW) = 2 * DW"
            | "1/(2 * SW(X)) = DW(X)"
            | "1/(2 * SW) = DW"
            | "1/(2J(XH))"
            | "1/(2J)XH"
            | "1/(4J)XH"
            | "1/(8J)XH for all multiplicities"
            | "1/SW = 2 * DW"
            | "1/SW(X) = 2 * DW(X)"
            | "10%"
            | "100% for Oneshot CTP gradients"
            | "100%"
            | "11%"
            | "12%"
            | "16"
            | "16% for DQF, 4% for TQF"
            | "2 * n"
            | "20.1% for C-13, 8.1% for N-15"
            | "30%"
            | "31%"
            | "32"
            | "4 * m"
            | "4 * n"
            | "4 * n, total number of scans: NS * TD0"
            | "4"
            | "40%"
            | "40.1% for C-13, 50.1% for N-15"
            | "50% for C-13, 70% for N-15"
            | "50%"
            | "8 * n"
            | "8 * n, total number of scans: NS * TD0"
            | "8"
            | "80%"
            | "= -0.5 for Crp60comp.4"
            | "= J(XH) long range"
            | "= J(XH)"
            | ">= 16"
            | "Crp60,0.5,20.1"
            | "Crp60_xfilt.2"
            | "Crp60comp.4"
            | "SMSQ10.100 or Difftrap"
            | "SMSQ10.100"
            | "[20us]"
            | "[30ms]"
            | "alpha, typically 0.2"
            | "delay for disk I/O [30 msec]"
            | "delay for evolution of long range couplings"
            | "delay for gradient recovery"
            | "delay for homospoil/gradient recovery"
            | "delay for power switching [20 usec]"
            | "delay to compensate for chemical shift evolution during"
            | "diffusion time (big DELTA)"
            | "eddy current delay (Te) [5 ms]"
            | "f1 channel - 20 to 90 degree high power pulse"
            | "f1 channel - 90 degree high power pulse"
            | "f1 channel - high power pulse"
            | "f1 channel - 180 degree high power pulse"
            | "f1 channel - 180 degree shaped pulse (Squa100.1000) [2 msec]"
            | "f1 channel - 180 degree shaped pulse"
            | "f1 channel - power level for TOCSY-spinlock"
            | "f1 channel - power level for presaturation"
            | "f1 channel - power level for pulse (default)"
            | "f1 channel - shaped pulse (180degree)"
            | "f1 channel - shaped pulse 180 degree"
            | "f1 channel - trim pulse [2.5 msec]"
            | "f2 channel - 90 degree high power pulse"
            | "f2 channel - 180 degree high power pulse"
            | "f2 channel - 180 degree shaped pulse for adiabatic matched sweep"
            | "f2 channel - 180 degree shaped pulse for inversion"
            | "f2 channel - 180 degree shaped pulse for refocussing"
            | "f2 channel - 90 degree pulse for decoupling sequence"
            | "f2 channel - 90 degree pulse for low power decoupling"
            | "f2 channel - power level for CPD/BB decoupling"
            | "f2 channel - power level for low power decoupling"
            | "f2 channel - power level for pulse (default)"
            | "f2 channel - power level for second CPD/BB decoupling"
            | "f2 channel - shaped pulse (180degree inversion)"
            | "f2 channel - shaped pulse (180degree refocussing)"
            | "f2 channel - shaped pulse 180 degree (adiabatic matched sweep)"
            | "for any flip angle"
            | "gradient pulse (little DELTA * 0.5)"
            | "gradient pulse (little DELTA*0.5)"
            | "gradient pulse 2 [500 usec]"
            | "gradient pulse 2 (spoil gradient)"
            | "homospoil/gradient pulse [1 msec]"
            | "homospoil/gradient pulse"
            | "incremented delay (2D) [3 usec]"
            | "incremented delay (2D)"
            | "mixing time"
            | "option -DFLAG_BLK for alternative gradient amplifier blanking and LOCK_HOLD handling"
            | "relaxation delay; 1-5 * T1"
            | "set d21 according to multiplicity selection"
            | "short delay [4 usec]"
            | "F1 Sweep width [ppm]"
            | "F1 Time domain size"
            | "acquisition time"
            | "cpd pulse for ch. 2"
            | "dwell time"
            | "file name for cpd2"
            | "frequency of ch. 1"
            | "frequency of ch. 2"
            | "group delay of digital filter"
            | "nucleus for channel 1"
            | "nucleus for channel 2"
            | "number of averages in 1D"
            | "number of averages in nD"
            | "number of dummy scans"
            | "scans to execute"
            | "sweep width in acquisition direction"
            | "variable counter list"
            | "variable delay list"
            | "options for zg"
    )
}

/// Parses a Bruker `uxnmr.info` spectrometer configuration file.
pub fn parse_uxnmr_info(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("uxnmr.info is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_title = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.bytes().all(|c| c == b'=' || c == b'-') {
            b.emit_rule_chars(np, b"=-")?;
            pos = np;
            continue;
        }
        if trimmed == "CONFIGURATION INFORMATION" {
            saw_title = true;
            let lead = skip_hws(data, pos, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"CONFIGURATION INFORMATION")?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if !saw_title {
            return Err(InstrumentError::InvalidBruker(format!(
                "uxnmr.info missing CONFIGURATION INFORMATION header at byte {pos}"
            )));
        }

        if let Some(colon_rel) = trimmed.find(':')
            && trimmed[..colon_rel].trim_ascii() == "Location"
        {
            let lead = skip_hws(data, pos, le);
            let val_start = skip_hws(data, lead + colon_rel + 1, le);
            let val_end = rtrim_hws(data, val_start, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"Location")?;
            b.emit_whitespace(lead + colon_rel)?;
            b.emit_fixed(b":")?;
            b.emit_whitespace(val_start)?;
            b.emit_string(val_end, StringRole::LabIdentifier)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        if !line.starts_with(' ')
            && !line.starts_with('\t')
            && !line.starts_with('-')
            && let Some(colon_rel) = line.find(':')
        {
            let key = line[..colon_rel].trim_ascii();
            let val_start = skip_hws(data, pos + colon_rel + 1, le);
            let val_end = rtrim_hws(data, val_start, le);
            let val = &text[val_start..val_end];
            let valid_known = matches!(
                key,
                "User"
                    | "Host"
                    | "Path"
                    | "Installed in"
                    | "Configured in"
                    | "Description"
                    | "Spectrometer"
                    | "Location"
                    | "Bruker Order"
                    | "Magnet System"
                    | "Date"
            ) || is_valid_uxnmr_kv(key, val);
            if !valid_known {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unknown or invalid uxnmr.info key '{key}' at byte {pos}"
                )));
            }
            b.emit_fixed(key.as_bytes())?;
            b.emit_whitespace(pos + colon_rel)?;
            b.emit_fixed(b":")?;
            b.emit_whitespace(val_start)?;
            match key {
                "User" => {
                    b.emit_string(val_end, StringRole::User)?;
                }
                "Host" => {
                    b.emit_string(val_end, StringRole::AuditHost)?;
                }
                "Path" | "Installed in" => {
                    b.emit_string(val_end, StringRole::Path)?;
                }
                "Configured in" => {
                    if let Some(c_rel) = val.find(':') {
                        b.emit_string(val_start + c_rel, StringRole::AuditHost)?;
                        b.emit_fixed(b":")?;
                        b.emit_string(val_end, StringRole::Path)?;
                    } else {
                        b.emit_string(val_end, StringRole::Path)?;
                    }
                }
                "Description" | "Spectrometer" | "Location" | "Bruker Order" => {
                    b.emit_string(val_end, StringRole::LabIdentifier)?;
                }
                "Magnet System" => {
                    if !val.is_empty() {
                        b.emit_string(val_end, StringRole::LabIdentifier)?;
                    }
                }
                "Date" => {
                    if !is_ctime_timestamp(val) {
                        return Err(InstrumentError::InvalidBruker(format!(
                            "invalid uxnmr.info Date '{val}' at byte {val_start}"
                        )));
                    }
                    b.emit_string(val_end, StringRole::Timestamp)?;
                }
                _ => {
                    b.emit_string(val_end, StringRole::VendorParam)?;
                }
            }
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        let lead = skip_hws(data, pos, le);
        let end = rtrim_hws(data, lead, le);
        if !is_exact_uxnmr_line(&text[lead..end]) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected uxnmr.info line at byte {pos}"
            )));
        }
        b.emit_whitespace(lead)?;
        b.emit_string(end, StringRole::VendorParam)?;
        b.emit_whitespace(np)?;
        pos = np;
    }

    if !saw_title {
        return Err(InstrumentError::InvalidBruker(
            "uxnmr.info missing CONFIGURATION INFORMATION header".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::UxnmrInfo)
}

fn is_valid_uxnmr_kv(key: &str, val: &str) -> bool {
    match key {
        "Release" => val
            .strip_prefix("TopSpin ")
            .is_some_and(is_valid_version_tail),
        "SPECTR-OS" => val
            .strip_prefix("Version ")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')),
        "1H-frequency" => val
            .strip_suffix(" MHz")
            .is_some_and(|n| is_number_token(n.trim_ascii())),
        "System" => {
            let toks: Vec<&str> = val.split_ascii_whitespace().collect();
            toks.len() == 5
                && toks[0] == "Avance"
                && matches!(toks[1], "Neo" | "NEO" | "III")
                && is_number_token(toks[2])
                && toks[3] == "NMR"
                && toks[4] == "spectrometer"
        }
        "OS" => {
            (val.starts_with("CentOS Linux release ") && val.ends_with(" (Core)"))
                && val["CentOS Linux release ".len()..val.len() - " (Core)".len()]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'.')
                || (val.starts_with("Windows ")
                    && val.contains(" (Vs ")
                    && val.contains(") Service Pack ")
                    && val.split_ascii_whitespace().all(|t| {
                        matches!(t, "Windows" | "(Vs" | "Service" | "Pack")
                            || is_number_token(t.trim_end_matches(')'))
                    }))
        }
        "CPU" => {
            val.starts_with("Intel(R) ")
                && val.ends_with(" MHz with Hyperthreading)")
                && val.split_ascii_whitespace().all(|t| {
                    matches!(
                        t,
                        "Intel(R)"
                            | "Core(TM)"
                            | "Xeon(R)"
                            | "CPU"
                            | "@"
                            | "cores"
                            | "at"
                            | "MHz"
                            | "with"
                            | "Hyperthreading)"
                            | "i5-8400H"
                            | "i7-4700EQ"
                            | "E5-1620"
                            | "v3"
                    ) || is_number_token(t.trim_start_matches('('))
                        || t.strip_suffix("GHz").is_some_and(is_number_token)
                })
        }
        "AQ-Rack"
        | "Amplifiers (AQS configuration)"
        | "Preamplifiers"
        | "Transmitters at the spectrometer subnet"
        | "Sample Changers at the spectrometer subnet"
        | "Bruker Power Distribution Units at the spectrometer subnet"
        | "Line Distribution Units at the spectrometer subnet" => val.is_empty(),
        "BSMS" => {
            val.starts_with("BSMS/")
                && (val.ends_with(" connected to ethernet")
                    || val.ends_with(" functionality available"))
                && val[5..val.find(' ').unwrap_or(5)]
                    .bytes()
                    .all(|b| b.is_ascii_digit())
        }
        "VTU" | "SampleCase" => {
            val.starts_with("in BSMS/")
                && val.ends_with(" connected to ethernet")
                && val["in BSMS/".len()..val.len() - " connected to ethernet".len()]
                    .bytes()
                    .all(|b| b.is_ascii_digit())
        }
        "IPSO" => val == "connected to spectrometer subnet",
        "AQS" => val
            .strip_prefix("connected to ")
            .and_then(|s| s.split_once(":/dev/tty"))
            .is_some_and(|(ip, tty)| {
                is_ipv4(ip) && !tty.is_empty() && tty.bytes().all(|b| b.is_ascii_digit())
            }),
        "Router" => {
            let toks: Vec<&str> = val.split_ascii_whitespace().collect();
            toks.len() == 2 && is_number_token(toks[0]) && toks[1] == "AQS-Minirouter"
        }
        "HPPR2" => {
            val == "- HPPR/2 preamplifier connected via AqRack"
                || val
                    .strip_prefix("- HPPR/2 preamplifier connected to ")
                    .and_then(|s| s.split_once(":/dev/tty"))
                    .is_some_and(|(ip, tty)| {
                        is_ipv4(ip) && !tty.is_empty() && tty.bytes().all(|b| b.is_ascii_digit())
                    })
        }
        _ if key.starts_with("Line Distribution Unit ") => {
            is_digits(&key["Line Distribution Unit ".len()..])
                && val.strip_prefix("PDU").is_some_and(is_digits)
        }
        _ if key.starts_with("Bruker Power Distribution Unit ") => {
            is_digits(&key["Bruker Power Distribution Unit ".len()..]) && val == "BPDU-BHMI"
        }
        _ if key.starts_with("Sample Changer ") => {
            is_digits(&key["Sample Changer ".len()..])
                && val.starts_with("BACS")
                && val
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }
        _ if key.starts_with("LTRX ") || key.starts_with("BLA-") => {
            val.is_empty() && is_uxnmr_hardware_id_line(key)
        }
        _ if key.starts_with("DRU") => is_digits(&key[3..]) && is_uxnmr_hardware_id_line(val),
        _ if key.starts_with("GCtrl") => is_digits(&key[5..]) && val == "connected to GAB in BSMS",
        _ if key.starts_with("transmitter ") => val.is_empty() && is_uxnmr_transmitter_header(key),
        _ => false,
    }
}

fn is_exact_uxnmr_line(line: &str) -> bool {
    let norm: String = line.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    if matches!(
        norm.as_str(),
        "Blanking cable connections (detected)"
            | "Gradient Controller cable connections"
            | "Preamplifier connections (detected)"
            | "RF cable connections (detected)"
            | "Logical Receiver/SGU configuration:"
            | "Number Addr Type HW-VS FW-VS ID ECL Name Description"
            | "RO Amplifier Module Nucleus Power/W Switchbox Name PN/SN/FW"
            | "_Slot_ SBSB _____________________Board_____________________"
            | "no LED display for tuning and matching"
            | "Controller: no Cover"
            | "Controller: no Cover, with Application firmware = aQ"
            | "Sequencer: FCube"
            | "Sequencer: GCube, TCube"
            | "Type : HPPR/2"
            | "- IPSO type: AQS"
            | "- DPP : none"
            | "- FREDs : none"
            | "- Lock: on L-TRX board"
            | "- Lock: on L-TRX board, supports 2H"
            | "- Lock: On L-TRX board, supports 2H"
            | "- Magnet polarity: SN (Bruker), uses standard H0 polarity"
            | "- Magnet polarity: SN (Bruker), uses standard H1 polarity"
            | "- Note: The ELCB firmware is too old."
            | "- Polarity: SN (Bruker)"
            | "- SLCB functionality: Available"
            | "(no tune) -> 1H -> (no receiver)"
            | "(no tune) -> 2H -> (no receiver)"
    ) {
        return true;
    }

    if let Some(rest) = norm.strip_prefix("PN=") {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return toks.len() == 4
            && is_part_no(toks[0].trim_end_matches(','))
            && toks[1].strip_prefix("SN=").is_some_and(is_digits)
            && toks[2] == "from"
            && is_digits(toks[3]);
    }
    if let Some(rest) = norm.strip_prefix("Controller: Cover/") {
        return is_digits(rest);
    }
    if let Some(rest) = norm.strip_prefix("Firmware Version: ") {
        return is_digits(rest);
    }
    if let Some(rest) = norm.strip_prefix("Connection: at IP ")
        && let Some((ip, pcie)) = rest.split_once(" via PCIe #")
    {
        return is_ipv4(ip) && is_digits(pcie);
    }
    if let Some(rest) = norm.strip_prefix("Devices: MTD at /dev/mtd") {
        return rest.split(", ").all(|part| {
            is_digits(part)
                || part
                    .strip_prefix("DRX at /dev/bbu/drx")
                    .is_some_and(is_dotted_digits)
                || part
                    .strip_prefix("RTD at /dev/bbu/rtd")
                    .is_some_and(is_dotted_digits)
                || part
                    .strip_prefix("GPROC at /dev/bbu/gproc")
                    .is_some_and(is_dotted_digits)
        });
    }
    if let Some(rest) = norm.strip_prefix("HPPR2: ") {
        return is_valid_uxnmr_kv("HPPR2", rest);
    }
    if let Some(rest) = norm.strip_prefix("Module ") {
        let mut parts = rest.splitn(2, " : ");
        if let (Some(idx), Some(desc)) = (parts.next(), parts.next()) {
            return is_digits(idx)
                && (matches!(
                    desc,
                    "1H" | "2H"
                        | "HPLNA 1H19F (reflection meter with CRP-Bias capability)"
                        | "XBB19F 2HP"
                        | "XBB19F 2HS"
                ) || desc
                    .strip_prefix("1H/2H 1H (virtual ")
                    .or_else(|| desc.strip_prefix("1H/2H 2H (virtual "))
                    .and_then(|s| s.strip_suffix("deg)"))
                    .and_then(|s| s.split_once(" Ohm reference: "))
                    .is_some_and(|(ohm, pct_deg)| {
                        is_number_token(ohm)
                            && pct_deg
                                .split_once("%/")
                                .is_some_and(|(a, b)| is_number_token(a) && is_number_token(b))
                    }));
        }
    }
    if let Some(rest) = norm.strip_prefix("Tune-TRX")
        && let Some((idx, tail)) = rest.split_once(" -> ")
        && let Some((mod_name, rec)) = tail.split_once(" -> REC")
    {
        return is_digits(idx)
            && is_digits(rec)
            && matches!(
                mod_name,
                "1H" | "2H" | "1H/2H 1H" | "1H/2H 2H" | "HPLNA 1H19F" | "XBB19F 2HP" | "XBB19F 2HS"
            );
    }
    if (norm.starts_with("TRX") || norm.starts_with("SGU")) && norm.contains(" output -> ") {
        return is_uxnmr_rf_cable_line(&norm);
    }
    if let Some(rest) = norm.strip_prefix("- ") {
        return is_uxnmr_dash_line(rest);
    }
    is_uxnmr_table_row(&norm)
}

fn is_uxnmr_dash_line(rest: &str) -> bool {
    if let Some(n) = rest
        .strip_prefix("FCube")
        .or_else(|| rest.strip_prefix("GCube"))
        .or_else(|| rest.strip_prefix("TCube"))
    {
        return is_digits(n);
    }
    if let Some(n) = rest
        .strip_prefix("Gradient resolution: ")
        .and_then(|s| s.strip_suffix(" us"))
    {
        return is_number_token(n);
    }
    if let Some(coils) = rest.strip_prefix("Active shims: ") {
        return !coils.is_empty()
            && coils
                .split_ascii_whitespace()
                .all(|c| in_closed_set(SHIM_COIL_NAMES, c));
    }
    if let Some(ip) = rest
        .strip_prefix("TCP/IP address = ")
        .or_else(|| rest.strip_prefix("TCP/IP address   = "))
    {
        return is_ipv4(ip);
    }
    if let Some(v) = rest
        .strip_prefix("ELCB firmware version = ")
        .or_else(|| rest.strip_prefix("Firmware VS = "))
        .or_else(|| rest.strip_prefix("Firmware Version = "))
        .or_else(|| rest.strip_prefix("SCB channels = "))
        .or_else(|| rest.strip_prefix("Fctrls: "))
        .or_else(|| rest.strip_prefix("Rctrl : "))
        .or_else(|| rest.strip_prefix("Tctrl : "))
    {
        return is_number_token(v) || is_dotted_digits(v);
    }
    if let Some(rest_d) = rest.strip_prefix("DRU")
        && let Some((n, tail)) = rest_d.split_once(" controls AQS-Rack and HPPR/")
    {
        return is_digits(n) && is_digits(tail);
    }
    if let Some(rest_g) = rest.strip_prefix("Gctrl")
        && let Some((n, tail)) = rest_g.split_once(": ")
    {
        return is_digits(n) && tail == "without digital preemphasis";
    }
    if let Some(rest_gab) = rest
        .strip_prefix("GAB current limits = ")
        .and_then(|s| s.strip_suffix(" (in A)"))
    {
        let parts: Vec<&str> = rest_gab.split(", ").collect();
        return parts.len() == 3
            && parts[0].strip_suffix("/X").is_some_and(is_number_token)
            && parts[1].strip_suffix("/Y").is_some_and(is_number_token)
            && parts[2].strip_suffix("/Z").is_some_and(is_number_token);
    }
    if let Some(rest_m) = rest.strip_prefix("Shim matrix file: ") {
        return rest_m
            .strip_suffix("aa.dat")
            .or_else(|| rest_m.strip_suffix("ca.dat"))
            .is_some_and(is_digits);
    }
    if let Some(rest_s) = rest.strip_prefix("Shim System = BOSS") {
        return rest_s
            .strip_suffix("-SB")
            .or_else(|| rest_s.strip_suffix("-BB"))
            .is_some_and(is_digits);
    }
    if let Some(rest_c) = rest.strip_prefix("Cryostat: D") {
        return !rest_c.is_empty() && rest_c.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    }
    if let Some(rest_m) = rest.strip_prefix("Magnet : BZH ") {
        return !rest_m.is_empty()
            && rest_m
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'B' | b'H'));
    }
    if let Some(rest_a) = rest.strip_prefix("amplifier ") {
        return (rest_a.ends_with(" needs no blanking") || rest_a.contains(" uses blanking "))
            && rest_a.split_ascii_whitespace().all(|t| {
                matches!(t, "needs" | "no" | "blanking" | "uses")
                    || is_digits(t)
                    || is_amp_channel_token(t)
            });
    }
    is_uxnmr_hardware_id_line(rest)
}

fn is_amp_channel_token(t: &str) -> bool {
    t.strip_prefix("B-")
        .or_else(|| t.strip_prefix("1H-"))
        .or_else(|| t.strip_prefix("2H-"))
        .or_else(|| t.strip_prefix('B'))
        .or_else(|| t.strip_prefix("1H"))
        .or_else(|| t.strip_prefix("2H"))
        .and_then(|s| s.strip_suffix('W'))
        .is_some_and(is_digits)
}

fn is_uxnmr_hardware_id_line(line: &str) -> bool {
    let toks: Vec<&str> = line.split_ascii_whitespace().collect();
    if !toks.contains(&"ECL") {
        return false;
    }
    toks.iter().all(|&t| {
        let base = t.trim_end_matches(':');
        is_number_token(base)
            || is_dotted_digits(base)
            || is_part_serial_slash(base)
            || base.strip_suffix('V').is_some_and(is_digits)
            || base.strip_prefix("BLA-W").is_some_and(|r| {
                !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            })
            || base
                .strip_prefix("SCB")
                .or_else(|| base.strip_prefix("VTU_VPSB"))
                .or_else(|| base.strip_prefix("COVER"))
                .or_else(|| base.strip_prefix("PSM"))
                .or_else(|| base.strip_prefix("AV"))
                .or_else(|| base.strip_prefix("GAB"))
                .or_else(|| base.strip_prefix("DRU"))
                .is_some_and(|r| {
                    !r.is_empty()
                        && r.bytes().all(|b| {
                            b.is_ascii_digit()
                                || matches!(b, b'-' | b'V' | b'I' | b'N' | b'A' | b'D')
                        })
                })
            || base.strip_prefix("Cover").is_some_and(|r| {
                !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit() || b == b'N')
            })
            || base
                .strip_prefix("BLABBH")
                .or_else(|| base.strip_prefix("BLA"))
                .is_some_and(|r| {
                    !r.is_empty()
                        && r.bytes()
                            .all(|b| b.is_ascii_digit() || matches!(b, b'H' | b'B' | b'/'))
                })
            || base.split('/').all(|p| {
                p.split('-').all(|q| {
                    is_number_token(q)
                        || matches!(
                            q,
                            "1H" | "2H" | "19F" | "BB" | "BSMS" | "SM" | "HPPR" | "EPU"
                        )
                })
            })
            || matches!(
                base,
                "=" | "ECL"
                    | "A"
                    | "B"
                    | "C"
                    | "D"
                    | "E"
                    | "F"
                    | "H"
                    | "I"
                    | "II"
                    | "DC"
                    | "LTRX"
                    | "L-TRX"
                    | "TRX"
                    | "REF"
                    | "RACK"
                    | "SCU"
                    | "GTU"
                    | "FANTRAY"
                    | "ELCB"
                    | "VTU_SPB"
                    | "SampleMail"
                    | "Amplifier"
                    | "Backplane"
                    | "Controller"
                    | "Fan"
                    | "tray"
                    | "Power"
                    | "Control"
                    | "Supply"
                    | "Variable"
                    | "GAB"
                    | "Z-Gradient"
                    | "VTC"
                    | "accessory"
                    | "active"
                    | "channel"
                    | "BCU"
                    | "N2-LEVELSONDE"
                    | "PIM"
                    | "PROBE"
                    | "MAIN"
                    | "CONTROL"
                    | "UNIT"
                    | "SYSTEM"
                    | "CHASSIS"
                    | "CONSOLE"
                    | "NB"
                    | "WIRED"
                    | "AQS"
                    | "BLA"
                    | "DRU"
                    | "INES"
                    | "PSM-A"
                    | "PSM-D"
                    | "PSM-B"
                    | "PSM-BLA"
                    | "SHIM"
                    | "CURRENT"
                    | "BOARD"
                    | "BD"
                    | "POWER"
                    | "SUPPLY"
                    | "VARIABLE"
                    | "SPB"
                    | "SENSOR"
                    | "&"
                    | "PNEUMATIC"
                    | "LOCK"
                    | "TRANSCEIVER"
                    | "REFERENCE"
                    | "CONTROLLER"
                    | "GT-CONTROLLER"
                    | "FAN"
                    | "TRAY"
                    | "PREAMP"
                    | "MODULE"
                    | "CRP"
                    | "HPLNA"
                    | "1H19F"
                    | "XBB19F"
                    | "2HP"
                    | "2HS"
                    | "Embedded"
                    | "Processing"
                    | "Unit"
                    | "{EPU}"
                    | "{GTU}"
                    | "D315"
                    | "D325"
                    | "D430"
                    | "BSMS/2"
                    | "SM/2"
                    | "HPPR/2"
                    | "EPU/2"
            )
    })
}

fn is_uxnmr_rf_cable_line(norm: &str) -> bool {
    let Some((lhs, rhs)) = norm.split_once(" output -> ") else {
        return false;
    };
    let lhs_toks: Vec<&str> = lhs.split_ascii_whitespace().collect();
    let valid_lhs = lhs_toks.len() == 2
        && (lhs_toks[0].strip_prefix("TRX").is_some_and(is_digits)
            || lhs_toks[0].strip_prefix("SGU").is_some_and(is_digits))
        && matches!(lhs_toks[1], "AUX" | "NORM");
    if !valid_lhs {
        return false;
    }
    if matches!(rhs, "open" | "TUNE signal input of HPPR") {
        return true;
    }
    let Some(rest) = rhs.strip_prefix("input ") else {
        return false;
    };
    let Some((in_n, after_in)) = rest.split_once(" of transmitter ") else {
        return false;
    };
    let Some((tx_n, paren)) = after_in.split_once(" (") else {
        return false;
    };
    let Some(inner) = paren.strip_suffix(')') else {
        return false;
    };
    is_digits(in_n) && is_digits(tx_n) && is_uxnmr_tx_spec(inner)
}

fn is_uxnmr_transmitter_header(key: &str) -> bool {
    let Some(rest) = key.strip_prefix("transmitter ") else {
        return false;
    };
    let Some((n, spec)) = rest.split_once(" = ") else {
        return false;
    };
    is_digits(n) && is_uxnmr_tx_spec(spec)
}

fn is_uxnmr_tx_spec(spec: &str) -> bool {
    let (body, ip_ok) = match spec.split_once(" at TCP/IP ") {
        Some((b, ip)) => (b, is_ipv4(ip)),
        None => (spec, true),
    };
    ip_ok
        && body.split_ascii_whitespace().all(|t| {
            is_number_token(t)
                || is_part_serial_slash(t)
                || t.split('/').all(|p| p.split('-').all(is_number_token))
                || matches!(
                    t,
                    "AV4"
                        | "BLABBH500/100"
                        | "BLABBH2H"
                        | "BLA2BB"
                        | "BSMS/2"
                        | "LOCK"
                        | "TRANSCEIVER"
                )
        })
}

fn is_uxnmr_table_row(norm: &str) -> bool {
    let toks: Vec<&str> = norm.split_ascii_whitespace().collect();
    if toks.len() < 4 {
        return false;
    }
    let first = toks[0];
    if !(is_digits(first) || first == "--") {
        return false;
    }
    toks[1..].iter().all(|&t| {
        is_number_token(t)
            || is_hex_prefixed(t)
            || is_part_serial_slash(t)
            || t.strip_prefix("FPGA-Vs=").is_some_and(is_digits)
            || t.strip_prefix('(')
                .and_then(|s| s.strip_suffix("CH)"))
                .is_some_and(is_digits)
            || t.split('/')
                .all(|p| p.split('-').all(|q| is_number_token(q) || q.is_empty()))
            || t.strip_prefix("BLA")
                .or_else(|| t.strip_prefix("SGU"))
                .or_else(|| t.strip_prefix("REC"))
                .or_else(|| t.strip_prefix("REF"))
                .or_else(|| t.strip_prefix("PS"))
                .is_some_and(|r| {
                    !r.is_empty()
                        && r.bytes().all(|b| {
                            b.is_ascii_digit() || matches!(b, b'B' | b'/' | b'-' | b'M' | b'D')
                        })
                })
            || matches!(
                t,
                "A" | "B"
                    | "S"
                    | "R"
                    | "X"
                    | "V"
                    | "N"
                    | "CD"
                    | "ECL"
                    | "MASTER"
                    | "AQS"
                    | "Rack"
                    | "Master"
                    | "SGU/2"
                    | "RXAD/2"
                    | "REF/400"
                    | "Reference"
                    | "Board"
                    | "for"
                    | "AQS/2"
                    | "AQS/3"
                    | "Receiver"
                    | "PSM-D"
                    | "Power"
                    | "Supply"
                    | "Module"
                    | "BLA2BB"
                    | "150/60"
                    | "20-400"
            )
    })
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_dotted_digits(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_digits)
}

fn is_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok())
}

fn is_hex_prefixed(s: &str) -> bool {
    s.strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn is_part_no(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && matches!(b[0], b'Z' | b'W' | b'H')
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

fn is_part_serial_slash(s: &str) -> bool {
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 2 {
        is_part_no(parts[0])
            && !parts[1].is_empty()
            && parts[1]
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'-'))
    } else if parts.len() == 3 {
        is_part_no(parts[0]) && is_digits(parts[1]) && (parts[2] == "-" || is_digits(parts[2]))
    } else {
        false
    }
}

/// Refuses XML markup the vendor files never hold, so every byte of it is accounted for: comments, processing
/// instructions, a declaration beyond version, encoding and standalone, and any namespace. roxmltree reports an
/// element or attribute by its local name and keeps `xmlns` declarations out of `attributes()`, so a prefix, a
/// namespace URI or an `xml:` attribute would otherwise ship unchecked.
fn reject_unaccounted_xml_markup(doc: &roxmltree::Document<'_>, xml: &str) -> Result<()> {
    for node in doc.descendants() {
        if node.is_element()
            && (node.tag_name().namespace().is_some()
                || node.namespaces().len() > 0
                || node.attributes().any(|a| a.namespace().is_some()))
        {
            return Err(InstrumentError::InvalidBruker(
                "XML namespace is not permitted".to_owned(),
            ));
        }
        if node.is_comment() {
            return Err(InstrumentError::InvalidBruker(
                "XML comment is not permitted".to_owned(),
            ));
        }
        if node.is_pi() {
            return Err(InstrumentError::InvalidBruker(
                "XML processing instruction is not permitted".to_owned(),
            ));
        }
    }
    if xml.contains("<!--") {
        return Err(InstrumentError::InvalidBruker(
            "XML comment is not permitted".to_owned(),
        ));
    }
    let trimmed = xml.trim_ascii_start();
    let after_decl = if let Some(rest) = trimmed.strip_prefix("<?xml ") {
        let Some(end) = rest.find("?>") else {
            return Err(InstrumentError::InvalidBruker(
                "unterminated XML declaration".to_owned(),
            ));
        };
        let decl = &rest[..end];
        if !decl.split_ascii_whitespace().all(|tok| {
            matches!(
                tok,
                "version=\"1.0\""
                    | "version='1.0'"
                    | "encoding=\"UTF-8\""
                    | "encoding='UTF-8'"
                    | "encoding=\"utf-8\""
                    | "encoding='utf-8'"
                    | "standalone=\"yes\""
                    | "standalone=\"no\""
            )
        }) {
            return Err(InstrumentError::InvalidBruker(
                "unexpected XML declaration attributes".to_owned(),
            ));
        }
        &rest[end + 2..]
    } else {
        trimmed
    };
    if after_decl.contains("<?") {
        return Err(InstrumentError::InvalidBruker(
            "XML processing instruction is not permitted".to_owned(),
        ));
    }
    Ok(())
}

/// Parses a Bruker `vtc_pid_settings` file (`VTC_REG_PID_SET_CH1=\` followed by `<pid_settings>` XML).
pub fn parse_vtc_pid_settings(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("vtc_pid_settings is not valid UTF-8".to_owned())
    })?;
    let (le, np) = line_bounds(data, 0);
    let first = text[..le].trim_ascii();
    if !first.starts_with("VTC_REG_PID_SET_CH") || !first.ends_with("=\\") {
        return Err(InstrumentError::InvalidBruker(
            "vtc_pid_settings invalid header line".to_owned(),
        ));
    }
    let ch_num = &first["VTC_REG_PID_SET_CH".len()..first.len() - 2];
    if !is_digits(ch_num) {
        return Err(InstrumentError::InvalidBruker(
            "vtc_pid_settings invalid channel number".to_owned(),
        ));
    }
    let xml_body = &text[np..];
    let doc = roxmltree::Document::parse(xml_body).map_err(|e| {
        InstrumentError::InvalidBruker(format!("vtc_pid_settings invalid XML: {e}"))
    })?;
    reject_unaccounted_xml_markup(&doc, xml_body)?;
    let root = doc.root_element();
    if root.tag_name().name() != "pid_settings" {
        return Err(InstrumentError::InvalidBruker(format!(
            "vtc_pid_settings unexpected root <{}>",
            root.tag_name().name()
        )));
    }
    for node in doc.descendants() {
        if node.is_element() {
            let tag = node.tag_name().name();
            if !matches!(
                tag,
                "pid_settings"
                    | "standard_pid"
                    | "temperature"
                    | "vta"
                    | "gasflow"
                    | "pics"
                    | "checksum"
                    | "heat_boost"
                    | "cool_boost"
                    | "boost"
                    | "adapt_pid"
                    | "cryo"
                    | "evaporator"
                    | "bcu_chiller"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "vtc_pid_settings unexpected tag <{tag}>"
                )));
            }
            for attr in node.attributes() {
                if attr.name() != "name" && !is_valid_vtc_attr(attr.name(), attr.value()) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "vtc_pid_settings invalid attribute {}='{}'",
                        attr.name(),
                        attr.value()
                    )));
                }
            }
        } else if node.is_text() && !node.text().unwrap_or("").trim_ascii().is_empty() {
            return Err(InstrumentError::InvalidBruker(
                "vtc_pid_settings unexpected text node".to_owned(),
            ));
        }
    }
    let masked_spans = scan_xml_masked_attrs(xml_body);
    let mut b = SpanBuilder::new(data);
    let lead = skip_hws(data, 0, le);
    b.emit_whitespace(lead)?;
    b.emit_fixed(b"VTC_REG_PID_SET_CH")?;
    b.emit_number(b.pos() + ch_num.len())?;
    b.emit_fixed(b"=\\")?;
    b.emit_whitespace(np)?;
    for (s, e, role) in masked_spans {
        let abs_s = np + s;
        let abs_e = np + e;
        if abs_s < b.pos() {
            return Err(InstrumentError::InvalidBruker(
                "overlapping XML attribute spans in vtc_pid_settings".to_owned(),
            ));
        }
        b.emit_string(abs_s, StringRole::VendorParam)?;
        b.emit_string(abs_e, role)?;
    }
    b.emit_string(data.len(), StringRole::VendorParam)?;
    b.finish(BrukerFileKind::VtcPidSettings)
}

/// Parses a Bruker `shimvalues` file.
pub fn parse_shimvalues(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("shimvalues is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if let Some(after_hdr) = trimmed.strip_prefix("#$$") {
            let Some((k, _)) = after_hdr.split_once('=') else {
                return Err(InstrumentError::InvalidBruker(format!(
                    "malformed shimvalues header at byte {pos}"
                )));
            };
            if !matches!(
                k,
                "PROBEIDENTIFIER"
                    | "PROBENAME"
                    | "MAGNETID"
                    | "CRYOSTATID"
                    | "SHIMID"
                    | "SHIMSYSTEM"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unknown shimvalues header key '{k}' at byte {pos}"
                )));
            }
            let lead = skip_hws(data, pos, le);
            let eq_pos = pos + line.find('=').unwrap_or(0) + 1;
            let val_start = skip_hws(data, eq_pos, le);
            let val_end = rtrim_hws(data, val_start, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"#$$")?;
            b.emit_fixed(k.as_bytes())?;
            b.emit_fixed(b"=")?;
            b.emit_whitespace(val_start)?;
            b.emit_string(val_end, StringRole::LabIdentifier)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.starts_with('#') {
            let lead = skip_hws(data, pos, le);
            let body_start = skip_hws(data, lead + 1, le);
            let body_end = rtrim_hws(data, body_start, le);
            let body = &text[body_start..body_end];
            if !body.is_empty() && !is_known_shim_comment(body) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unrecognized shimvalues comment at byte {pos}"
                )));
            }
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"#")?;
            b.emit_whitespace(body_start)?;
            if body_start < body_end {
                b.emit_string(body_end, StringRole::VendorHeader)?;
            }
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        let parts: Vec<&str> = trimmed.split_ascii_whitespace().collect();
        if parts.len() == 2 && is_shim_coil_name(parts[0]) && is_number_token(parts[1]) {
            let lead = skip_hws(data, pos, le);
            let num_start = skip_hws(data, lead + parts[0].len(), le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(parts[0].as_bytes())?;
            b.emit_whitespace(num_start)?;
            b.emit_number(num_start + parts[1].len())?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if let Some(after_shim) = trimmed.strip_prefix("SHIM_SETTING")
            && let Some(open_idx) = after_shim.find('[')
            && after_shim[..open_idx].trim_ascii().is_empty()
            && let Some(close_rel) = after_shim[open_idx + 1..].find(']')
        {
            let idx_str = after_shim[open_idx + 1..open_idx + 1 + close_rel].trim_ascii();
            let val_str = after_shim[open_idx + 1 + close_rel + 1..].trim_ascii();
            if !idx_str.is_empty()
                && idx_str.bytes().all(|c| c.is_ascii_digit())
                && is_number_token(val_str)
            {
                let lead = skip_hws(data, pos, le);
                b.emit_whitespace(lead)?;
                b.emit_fixed(b"SHIM_SETTING")?;
                let open_abs = skip_hws(data, b.pos(), le);
                b.emit_whitespace(open_abs)?;
                b.emit_fixed(b"[")?;
                let idx_start = skip_hws(data, b.pos(), le);
                b.emit_whitespace(idx_start)?;
                b.emit_number(idx_start + idx_str.len())?;
                let close_abs = skip_hws(data, b.pos(), le);
                b.emit_whitespace(close_abs)?;
                b.emit_fixed(b"]")?;
                let val_start = skip_hws(data, b.pos(), le);
                b.emit_whitespace(val_start)?;
                b.emit_number(val_start + val_str.len())?;
                b.emit_whitespace(np)?;
                pos = np;
                continue;
            }
        }

        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected shimvalues line at byte {pos}"
        )));
    }

    b.finish(BrukerFileKind::ShimValues)
}

fn is_shim_coil_name(s: &str) -> bool {
    in_closed_set(SHIM_COIL_NAMES, s)
}

/// Parses a Bruker `topshimreport` file.
pub fn parse_topshimreport(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("topshimreport is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_run = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.bytes().all(|c| c == b'=' || c == b'-') {
            b.emit_rule_chars(np, b"=-")?;
            pos = np;
            continue;
        }
        if trimmed == "New TopShim run:" {
            saw_run = true;
            let lead = skip_hws(data, pos, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"New TopShim run:")?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if !saw_run {
            return Err(InstrumentError::InvalidBruker(format!(
                "topshimreport missing 'New TopShim run:' at byte {pos}"
            )));
        }

        let lead = skip_hws(data, pos, le);
        let end = rtrim_hws(data, lead, le);
        let body = &text[lead..end];
        if let Some(after_probe) = body.strip_prefix("probe =") {
            let val_start = skip_hws(data, lead + "probe =".len(), end);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"probe =")?;
            b.emit_whitespace(val_start)?;
            if !after_probe.trim_ascii().is_empty() {
                b.emit_string(end, StringRole::LabIdentifier)?;
            }
            b.emit_whitespace(np)?;
        } else if let Some(after_solv) = body.strip_prefix("solvent =") {
            let val_start = skip_hws(data, lead + "solvent =".len(), end);
            let solv = after_solv.trim_ascii();
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"solvent =")?;
            b.emit_whitespace(val_start)?;
            if !solv.is_empty() {
                let role = if in_closed_set(VENDOR_SOLVENTS, solv) {
                    StringRole::VendorParam
                } else {
                    StringRole::LabIdentifier
                };
                b.emit_string(end, role)?;
            }
            b.emit_whitespace(np)?;
        } else if is_filesystem_path(body) || is_masked_placeholder(body) {
            b.emit_whitespace(lead)?;
            b.emit_string(end, StringRole::Path)?;
            b.emit_whitespace(np)?;
        } else if is_exact_topshim_line(body) {
            b.emit_whitespace(lead)?;
            b.emit_string(end, StringRole::VendorParam)?;
            b.emit_whitespace(np)?;
        } else {
            return Err(InstrumentError::InvalidBruker(format!(
                "unrecognized topshimreport line at byte {pos}"
            )));
        }
        pos = np;
    }

    if !saw_run {
        return Err(InstrumentError::InvalidBruker(
            "topshimreport missing 'New TopShim run:'".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::TopShimReport)
}

/// Parses a Bruker `adcInfo_TRX*.xml` file.
pub fn parse_adcinfo_xml(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("adcInfo XML is not valid UTF-8".to_owned()))?;
    let doc = roxmltree::Document::parse(text)
        .map_err(|e| InstrumentError::InvalidBruker(format!("invalid adcInfo XML: {e}")))?;
    reject_unaccounted_xml_markup(&doc, text)?;
    let root = doc.root_element();
    if root.tag_name().name() != "TRX" {
        return Err(InstrumentError::InvalidBruker(format!(
            "adcInfo XML unexpected root <{}>",
            root.tag_name().name()
        )));
    }
    for node in doc.descendants() {
        if node.is_element() {
            let tag = node.tag_name().name();
            if !matches!(
                tag,
                "TRX"
                    | "summary"
                    | "maxAdcModulation"
                    | "minAdcModulation"
                    | "adcModulation"
                    | "utcDate"
                    | "adcModulationPercent"
                    | "numScan"
                    | "numExp"
                    | "adcOverflow"
                    | "warning"
                    | "info"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "adcInfo XML unexpected tag <{tag}>"
                )));
            }
            for attr in node.attributes() {
                if attr.name() != "channel" || !attr.value().bytes().all(|c| c.is_ascii_digit()) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "adcInfo XML unexpected attribute {}",
                        attr.name()
                    )));
                }
            }
        } else if node.is_text() {
            let val = node.text().unwrap_or("").trim_ascii();
            if !val.is_empty() {
                let parent_tag = node.parent_element().map_or("", |p| p.tag_name().name());
                if !is_valid_adc_text(parent_tag, val) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "adcInfo XML unexpected text '{val}' in <{parent_tag}>"
                    )));
                }
            }
        }
    }
    let mut b = SpanBuilder::new(data);
    b.emit_string(data.len(), StringRole::VendorParam)?;
    b.finish(BrukerFileKind::AdcInfoXml)
}

/// Parses a Bruker `peaklist.xml` or `solventlist.xml` file, locating `creator`, `owner`,
/// `name`, and `source` attributes by exact byte range.
pub fn parse_peaklist_xml(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("peaklist.xml is not valid UTF-8".to_owned())
    })?;
    let doc = roxmltree::Document::parse(text)
        .map_err(|e| InstrumentError::InvalidBruker(format!("invalid peaklist.xml: {e}")))?;
    reject_unaccounted_xml_markup(&doc, text)?;
    let root = doc.root_element();
    if root.tag_name().name() != "PeakList" {
        return Err(InstrumentError::InvalidBruker(format!(
            "peaklist.xml unexpected root <{}>",
            root.tag_name().name()
        )));
    }

    for node in doc.descendants() {
        if node.is_element() {
            let tag = node.tag_name().name();
            if !matches!(
                tag,
                "PeakList"
                    | "PeakList1D"
                    | "PeakList2D"
                    | "PeakList1DHeader"
                    | "PeakList2DHeader"
                    | "PeakPickDetails"
                    | "Peak1D"
                    | "Peak2D"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "peaklist.xml unexpected tag <{tag}>"
                )));
            }
            for attr in node.attributes() {
                match attr.name() {
                    "creator" | "owner" | "name" | "source" | "annotation" | "comment"
                    | "label" => {}
                    "date" | "modified" => {
                        if !is_iso_datetime_token(attr.value()) {
                            return Err(InstrumentError::InvalidBruker(format!(
                                "peaklist.xml invalid timestamp in attribute '{}'",
                                attr.name()
                            )));
                        }
                    }
                    "expNo" | "procNo" | "type" => {
                        let val = attr.value();
                        if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                            return Err(InstrumentError::InvalidBruker(format!(
                                "peaklist.xml non-integer value in attribute '{}'",
                                attr.name()
                            )));
                        }
                    }
                    "F1" | "F2" | "intensity" | "volume" | "width" | "F1_ppm" | "F2_ppm" => {
                        if !is_number_token(attr.value()) {
                            return Err(InstrumentError::InvalidBruker(format!(
                                "peaklist.xml non-numeric value in attribute '{}'",
                                attr.name()
                            )));
                        }
                    }
                    other => {
                        return Err(InstrumentError::InvalidBruker(format!(
                            "peaklist.xml unexpected attribute '{other}'"
                        )));
                    }
                }
            }
        } else if node.is_text() {
            let val = node.text().unwrap_or("").trim_ascii();
            if !val.is_empty() {
                let parent_tag = node.parent_element().map_or("", |p| p.tag_name().name());
                if parent_tag != "PeakPickDetails" || !is_valid_peak_pick_details(val) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "peaklist.xml unexpected text content in <{parent_tag}>"
                    )));
                }
            }
        }
    }

    let masked_spans = scan_xml_masked_attrs(text);
    let mut b = SpanBuilder::new(data);
    for (s, e, role) in masked_spans {
        if s < b.pos() {
            return Err(InstrumentError::InvalidBruker(
                "overlapping XML attribute spans".to_owned(),
            ));
        }
        b.emit_string(s, StringRole::VendorParam)?;
        b.emit_string(e, role)?;
    }
    b.emit_string(data.len(), StringRole::VendorParam)?;
    b.finish(BrukerFileKind::PeakListXml)
}

fn scan_xml_masked_attrs(text: &str) -> Vec<(usize, usize, StringRole)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(lt_rel) = text[i..].find('<') else {
            break;
        };
        let tag_start = i + lt_rel;
        if text[tag_start..].starts_with("<?") || text[tag_start..].starts_with("</") {
            let Some(gt_rel) = text[tag_start..].find('>') else {
                break;
            };
            i = tag_start + gt_rel + 1;
            continue;
        }
        let mut cur = tag_start + 1;
        while cur < bytes.len()
            && !bytes[cur].is_ascii_whitespace()
            && bytes[cur] != b'>'
            && bytes[cur] != b'/'
        {
            cur += 1;
        }
        while cur < bytes.len() {
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if cur >= bytes.len() || bytes[cur] == b'>' || bytes[cur] == b'/' {
                if bytes.get(cur) == Some(&b'/') {
                    cur += 1;
                }
                if bytes.get(cur) == Some(&b'>') {
                    cur += 1;
                }
                break;
            }
            let name_start = cur;
            while cur < bytes.len()
                && !bytes[cur].is_ascii_whitespace()
                && bytes[cur] != b'='
                && bytes[cur] != b'>'
            {
                cur += 1;
            }
            let attr_name = &text[name_start..cur];
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes.get(cur) != Some(&b'=') {
                break;
            }
            cur += 1;
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            let Some(&quote) = bytes.get(cur) else {
                break;
            };
            if quote != b'"' && quote != b'\'' {
                break;
            }
            let val_start = cur + 1;
            let Some(end_rel) = text[val_start..].find(quote as char) else {
                break;
            };
            let val_end = val_start + end_rel;
            cur = val_end + 1;
            let role = match attr_name {
                "creator" | "owner" => Some(StringRole::XmlPerson),
                "name" => Some(StringRole::DatasetName),
                "source" => Some(StringRole::Path),
                "annotation" | "comment" | "label" => Some(StringRole::SampleTitle),
                _ => None,
            };
            if let Some(role) = role
                && val_start < val_end
            {
                out.push((val_start, val_end, role));
            }
        }
        i = cur;
    }
    out
}

/// Parses a Bruker region list (`intrng`, `peakrng`, `reg`, `solvents.reg`, `peaklist`).
pub fn parse_region_list(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("region list is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut first_line = true;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if first_line {
            first_line = false;
            let head_tok = trimmed.split_ascii_whitespace().next().unwrap_or("");
            if !matches!(head_tok, "A" | "P" | "H" | "S" | "I") {
                return Err(InstrumentError::InvalidBruker(format!(
                    "region list invalid header '{head_tok}' at byte {pos}"
                )));
            }
            let (before_cmt, after_cmt) = line.split_once('#').unwrap_or((line, ""));
            if !after_cmt.trim_ascii().is_empty()
                && !is_known_region_comment(after_cmt.trim_ascii())
            {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unrecognized region list header comment at byte {pos}"
                )));
            }
            for tok in before_cmt.split_ascii_whitespace().skip(1) {
                if !is_number_token(tok) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "region list non-numeric header value '{tok}' at byte {pos}"
                    )));
                }
            }
            b.emit_string(le, StringRole::VendorHeader)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.starts_with('#') {
            parse_hash_comment_or_stamp(&mut b, text, pos, le, np, is_known_region_comment)?;
            pos = np;
            continue;
        }

        let (nums_part, cmt_part) = match line.find('#') {
            Some(idx) => (&line[..idx], Some(pos + idx)),
            None => (line, None),
        };
        let nums_end_abs = cmt_part.unwrap_or(le);
        let nums_start = skip_hws(data, pos, nums_end_abs);
        let nums_end = rtrim_hws(data, nums_start, nums_end_abs);
        if nums_start == nums_end {
            return Err(InstrumentError::InvalidBruker(format!(
                "empty numeric row in region list at byte {pos}"
            )));
        }
        for tok in nums_part.split_ascii_whitespace() {
            if !is_number_token(tok) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "non-numeric token '{tok}' in region list at byte {pos}"
                )));
            }
        }
        b.emit_whitespace(nums_start)?;
        b.emit_numeric_array(nums_end)?;
        if let Some(cmt_pos) = cmt_part {
            let cmt_body = text[cmt_pos + 1..le].trim_ascii();
            if !cmt_body.is_empty() && !is_known_region_comment(cmt_body) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unrecognized inline region comment at byte {cmt_pos}"
                )));
            }
            b.emit_whitespace(cmt_pos)?;
            b.emit_string(le, StringRole::VendorHeader)?;
        }
        b.emit_whitespace(np)?;
        pos = np;
    }

    b.finish(BrukerFileKind::RegionList)
}

fn parse_hash_comment_or_stamp(
    b: &mut SpanBuilder<'_>,
    text: &str,
    pos: usize,
    le: usize,
    np: usize,
    is_allowed_vendor: fn(&str) -> bool,
) -> Result<()> {
    let lead = skip_hws(text.as_bytes(), pos, le);
    let body_start = skip_hws(text.as_bytes(), lead + 1, le);
    let body_end = rtrim_hws(text.as_bytes(), body_start, le);
    b.emit_whitespace(lead)?;
    b.emit_fixed(b"#")?;
    if body_start == body_end {
        return b.emit_whitespace(np);
    }
    let body = &text[body_start..body_end];
    if let Some((ts_len, login_rel)) = parse_stamp_parts(body) {
        b.emit_whitespace(body_start)?;
        b.emit_string(body_start + ts_len, StringRole::Timestamp)?;
        b.emit_whitespace(body_start + login_rel)?;
        b.emit_string(body_end, StringRole::LoginStamp)?;
        return b.emit_whitespace(np);
    }
    if is_filesystem_path(body) || is_masked_placeholder(body) {
        b.emit_whitespace(body_start)?;
        b.emit_string(body_end, StringRole::Path)?;
        return b.emit_whitespace(np);
    }
    if !is_allowed_vendor(body) {
        return Err(InstrumentError::InvalidBruker(format!(
            "unrecognized '#' comment at byte {pos}"
        )));
    }
    b.emit_whitespace(body_start)?;
    b.emit_string(body_end, StringRole::VendorHeader)?;
    b.emit_whitespace(np)
}

/// Parses a Bruker `integrals.txt` or `int1d` table.
pub fn parse_integrals_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("integrals table is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.bytes().all(|c| c == b'-' || c == b'=') {
            b.emit_rule_chars(np, b"-=")?;
            pos = np;
            continue;
        }
        if trimmed == "Current data set:" {
            let lead = skip_hws(data, pos, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"Current data set:")?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed
            .split_ascii_whitespace()
            .all(|tok| matches!(tok, "Number" | "Integrated" | "Region" | "Integral"))
        {
            let mut cur = pos;
            while cur < le {
                let ws = skip_hws(data, cur, le);
                b.emit_whitespace(ws)?;
                cur = ws;
                if cur >= le {
                    break;
                }
                let tok_end = cur
                    + data[cur..le]
                        .iter()
                        .take_while(|c| !c.is_ascii_whitespace())
                        .count();
                let lit: &[u8] = match &text[cur..tok_end] {
                    "Number" => b"Number",
                    "Integrated" => b"Integrated",
                    "Region" => b"Region",
                    "Integral" => b"Integral",
                    _ => {
                        return Err(InstrumentError::InvalidBruker(format!(
                            "unexpected integrals header token at byte {cur}"
                        )));
                    }
                };
                b.emit_fixed(lit)?;
                cur = tok_end;
            }
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if parse_keyed_export_line(&mut b, text, pos, le, np)? {
            pos = np;
            continue;
        }
        if trimmed.split_ascii_whitespace().all(is_number_token) {
            let s = skip_hws(data, pos, le);
            let e = rtrim_hws(data, s, le);
            b.emit_whitespace(s)?;
            b.emit_numeric_array(e)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected integrals table line at byte {pos}"
        )));
    }

    b.finish(BrukerFileKind::IntegralsTable)
}

enum ExportVal {
    String(usize, usize, StringRole),
    Number(usize, usize),
    Empty,
}

/// Parses a TopSpin export metadata line with `NAME =`, `DU =`, `DATPATH =`, `USER =`,
/// `EXPNO =`, `PROCNO =` (tab-, space-, or comma-separated).
fn parse_keyed_export_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    pos: usize,
    le: usize,
    np: usize,
) -> Result<bool> {
    let line = &text[pos..le];
    if !line.contains('=') {
        return Ok(false);
    }
    let has_known = ["NAME", "USER", "DU", "DATPATH", "EXPNO", "PROCNO"]
        .iter()
        .any(|k| line.contains(k));
    if !has_known {
        return Ok(false);
    }

    let mut entries: Vec<(&'static str, usize, usize, ExportVal)> = Vec::new();
    let mut cur = 0usize;
    let bytes = line.as_bytes();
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
        let key: &'static str = match &line[key_start..cur] {
            "NAME" => "NAME",
            "USER" => "USER",
            "DU" => "DU",
            "DATPATH" => "DATPATH",
            "EXPNO" => "EXPNO",
            "PROCNO" => "PROCNO",
            _ => return Ok(false),
        };
        while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
            cur += 1;
        }
        if bytes.get(cur) != Some(&b'=') {
            return Ok(false);
        }
        let eq_rel = cur;
        cur += 1;
        while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
            cur += 1;
        }
        let val_start = cur;
        let val_end = find_export_val_end(line, val_start);
        cur = val_end;
        let trimmed_end = rtrim_hws(bytes, val_start, val_end);
        let ev = match key {
            "NAME" => {
                if val_start < trimmed_end {
                    ExportVal::String(pos + val_start, pos + trimmed_end, StringRole::DatasetName)
                } else {
                    ExportVal::Empty
                }
            }
            "USER" => {
                if val_start < trimmed_end {
                    ExportVal::String(pos + val_start, pos + trimmed_end, StringRole::User)
                } else {
                    ExportVal::Empty
                }
            }
            "DU" | "DATPATH" => {
                if val_start < trimmed_end {
                    ExportVal::String(pos + val_start, pos + trimmed_end, StringRole::Path)
                } else {
                    ExportVal::Empty
                }
            }
            "EXPNO" | "PROCNO" => {
                if !is_number_token(&line[val_start..trimmed_end]) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "non-numeric {key} at byte {}",
                        pos + val_start
                    )));
                }
                ExportVal::Number(pos + val_start, pos + trimmed_end)
            }
            _ => return Ok(false),
        };
        entries.push((key, pos + key_start, pos + eq_rel, ev));
    }

    for (key, k_start, eq_pos, ev) in entries {
        while b.pos() < k_start {
            if text.as_bytes()[b.pos()] == b',' {
                b.emit_fixed(b",")?;
            } else {
                let ws_end = skip_hws(text.as_bytes(), b.pos(), k_start);
                b.emit_whitespace(ws_end)?;
            }
        }
        b.emit_fixed(key.as_bytes())?;
        b.emit_whitespace(eq_pos)?;
        b.emit_fixed(b"=")?;
        match ev {
            ExportVal::String(s, e, role) => {
                b.emit_whitespace(s)?;
                b.emit_string(e, role)?;
            }
            ExportVal::Number(s, e) => {
                b.emit_whitespace(s)?;
                b.emit_number(e)?;
            }
            ExportVal::Empty => {}
        }
    }
    while b.pos() < le && text.as_bytes()[b.pos()] == b',' {
        b.emit_fixed(b",")?;
        let ws_end = skip_hws(text.as_bytes(), b.pos(), le);
        b.emit_whitespace(ws_end)?;
    }
    b.emit_whitespace(np)?;
    Ok(true)
}

fn find_export_val_end(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b',' || bytes[i] == b'\t' {
            return i;
        }
        if bytes[i] == b' ' {
            let mut j = i;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let rest = &line[j..];
            for kw in ["NAME", "USER", "DU", "DATPATH", "EXPNO", "PROCNO"] {
                if let Some(after) = rest.strip_prefix(kw) {
                    let after_ws = after.trim_start_matches([' ', '\t']);
                    if after_ws.starts_with('=') {
                        return i;
                    }
                }
            }
        }
        i += 1;
    }
    bytes.len()
}

/// Parses a Bruker `peak.txt` export (`DU=..., USER=..., NAME=..., EXPNO=..., PROCNO=...`).
pub fn parse_peak_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("peak.txt is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_header = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if parse_keyed_export_line(&mut b, text, pos, le, np)? {
            saw_header = true;
            pos = np;
            continue;
        }
        if trimmed.split_ascii_whitespace().all(is_number_token) {
            let s = skip_hws(data, pos, le);
            let e = rtrim_hws(data, s, le);
            b.emit_whitespace(s)?;
            b.emit_numeric_array(e)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected peak.txt line at byte {pos}"
        )));
    }
    if !saw_header {
        return Err(InstrumentError::InvalidBruker(
            "peak.txt missing header line".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::PeakTable)
}

/// Parses a Bruker `parm.txt` parameter printout.
pub fn parse_parm_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("parm.txt is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.bytes().all(|c| c == b'=') {
            b.emit_rule_chars(np, b"=")?;
            pos = np;
            continue;
        }
        if matches!(
            trimmed,
            "Current Data Parameters"
                | "F1 - Acquisition Parameters"
                | "F2 - Acquisition Parameters"
                | "F3 - Acquisition Parameters"
                | "F1 - Processing parameters"
                | "F2 - Processing parameters"
                | "F3 - Processing parameters"
                | "CHANNEL f1 ========"
                | "CHANNEL f2 ========"
                | "CHANNEL f3 ========"
        ) {
            let lead = skip_hws(data, pos, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(trimmed.as_bytes())?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        let lead = skip_hws(data, pos, le);
        let tok_end = lead
            + text[lead..le]
                .bytes()
                .take_while(|c| !c.is_ascii_whitespace())
                .count();
        let key = &text[lead..tok_end];
        let val_start = skip_hws(data, tok_end, le);
        let val_end = rtrim_hws(data, val_start, le);

        if matches!(
            key,
            "NAME" | "USER" | "DU" | "DATPATH" | "INSTRUM" | "PROBHD"
        ) {
            let role = match key {
                "NAME" => StringRole::DatasetName,
                "USER" => StringRole::User,
                "DU" | "DATPATH" => StringRole::Path,
                _ => StringRole::LabIdentifier,
            };
            b.emit_whitespace(lead)?;
            b.emit_fixed(key.as_bytes())?;
            b.emit_whitespace(val_start)?;
            b.emit_string(val_end, role)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        if matches!(key, "SOLVENT" | "PULPROG") {
            let val = &text[val_start..val_end];
            let role = if (key == "SOLVENT" && in_closed_set(VENDOR_SOLVENTS, val))
                || (key == "PULPROG" && in_closed_set(VENDOR_PULPROGS, val))
            {
                StringRole::VendorParam
            } else {
                StringRole::LabIdentifier
            };
            b.emit_whitespace(lead)?;
            b.emit_fixed(key.as_bytes())?;
            b.emit_whitespace(val_start)?;
            b.emit_string(val_end, role)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        if is_known_parm_key(key) && val_start <= val_end {
            b.emit_whitespace(lead)?;
            b.emit_fixed(key.as_bytes())?;
            b.emit_whitespace(val_start)?;
            if val_start < val_end {
                let val = &text[val_start..val_end];
                if is_number_token(val) {
                    b.emit_number(val_end)?;
                } else if is_valid_parm_value(key, val) {
                    b.emit_string(val_end, StringRole::VendorParam)?;
                } else {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "unexpected parm.txt value for '{key}' at byte {val_start}"
                    )));
                }
            }
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }

        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected parm.txt line at byte {pos}"
        )));
    }

    b.finish(BrukerFileKind::ParmTable)
}

/// Parses a TopSpin multiplet or correlation table (`multiplet.txt`, `multiplethz.txt`,
/// `daisymultiplet.txt`, `daisymultiplethz.txt`, `mol2ppm.txt`).
pub fn parse_multiplet_table(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("multiplet table is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_topspin = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.bytes().all(|c| c == b'-' || c == b'=') {
            b.emit_rule_chars(np, b"-=")?;
            pos = np;
            continue;
        }
        if trimmed.starts_with('#') {
            if trimmed.contains("TOPSPIN") {
                saw_topspin = true;
            }
            parse_hash_comment_or_stamp(&mut b, text, pos, le, np, is_known_multiplet_header)?;
            pos = np;
            continue;
        }
        if !saw_topspin {
            return Err(InstrumentError::InvalidBruker(format!(
                "multiplet table missing '# TOPSPIN' header at byte {pos}"
            )));
        }
        let lead = skip_hws(data, pos, le);
        let end = rtrim_hws(data, lead, le);
        if !is_valid_multiplet_row(&text[lead..end]) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected multiplet table row at byte {pos}"
            )));
        }
        b.emit_whitespace(lead)?;
        b.emit_string(end, StringRole::VendorParam)?;
        b.emit_whitespace(np)?;
        pos = np;
    }

    if !saw_topspin {
        return Err(InstrumentError::InvalidBruker(
            "multiplet table missing '# TOPSPIN' header".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::MultipletTable)
}

/// Parses a Bruker TopSpin portfolio file (`portf`, `portfolio.por`).
pub fn parse_portfolio(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("portfolio is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let (le0, np0) = line_bounds(data, 0);
    if let Some(ver) = text[..le0].trim_ascii().strip_prefix("#!Portfolio ") {
        let ver_trimmed = ver.trim_ascii();
        if !is_number_token(ver_trimmed) {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid portfolio version '{ver}'"
            )));
        }
        let lead = skip_hws(data, 0, le0);
        b.emit_whitespace(lead)?;
        b.emit_fixed(b"#!Portfolio")?;
        let v_start = skip_hws(data, b.pos(), le0);
        b.emit_whitespace(v_start)?;
        b.emit_number(v_start + ver_trimmed.len())?;
        b.emit_whitespace(np0)?;
        pos = np0;
    }

    if pos < data.len() {
        let (le1, np1) = line_bounds(data, pos);
        let line1 = text[pos..le1].trim_ascii();
        let mut parts = line1.split_ascii_whitespace();
        let first = parts.next().unwrap_or("");
        if !is_number_token(first) {
            return Err(InstrumentError::InvalidBruker(format!(
                "portfolio invalid count line at byte {pos}"
            )));
        }
        let second = parts.next();
        if parts.next().is_some() {
            return Err(InstrumentError::InvalidBruker(format!(
                "portfolio unexpected extra token on count line at byte {pos}"
            )));
        }
        let lead = skip_hws(data, pos, le1);
        b.emit_whitespace(lead)?;
        b.emit_number(lead + first.len())?;
        if let Some(second) = second {
            let s_start = skip_hws(data, b.pos(), le1);
            b.emit_whitespace(s_start)?;
            if second == "/dummy" {
                b.emit_fixed(b"/dummy")?;
            } else if is_filesystem_path(second) || is_masked_placeholder(second) {
                b.emit_string(s_start + second.len(), StringRole::Path)?;
            } else {
                return Err(InstrumentError::InvalidBruker(format!(
                    "portfolio unexpected token '{second}' at byte {pos}"
                )));
            }
        }
        b.emit_whitespace(np1)?;
        pos = np1;
    }

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        if line.trim_ascii().is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        let Some(entry) = parse_portfolio_entry(line) else {
            return Err(InstrumentError::InvalidBruker(format!(
                "malformed portfolio entry at byte {pos}"
            )));
        };
        let lead = skip_hws(data, pos, le);
        b.emit_whitespace(lead)?;
        b.emit_fixed(b"\"")?;
        if let Some((ip_start, ip_end, port_end)) = entry.corbaloc {
            b.emit_fixed(b"corbaloc:iiop:")?;
            let ip_str = &line[ip_start..ip_end];
            for (idx, octet) in ip_str.split('.').enumerate() {
                if idx > 0 {
                    b.emit_fixed(b".")?;
                }
                b.emit_number(b.pos() + octet.len())?;
            }
            b.emit_fixed(b":")?;
            b.emit_number(pos + port_end)?;
            b.emit_fixed(b"/NMRDataServer##%")?;
        }
        b.emit_string(pos + entry.path_end, StringRole::Path)?;
        b.emit_fixed(b"\"")?;
        b.emit_whitespace(pos + entry.name_start - 1)?;
        b.emit_fixed(b"\"")?;
        b.emit_string(pos + entry.name_end, StringRole::DatasetName)?;
        b.emit_fixed(b"\"")?;
        let mut cur = pos + entry.name_end + 1;
        while cur < le {
            let ws = skip_hws(data, cur, le);
            b.emit_whitespace(ws)?;
            cur = ws;
            if cur >= le {
                break;
            }
            let num_end = cur
                + data[cur..le]
                    .iter()
                    .take_while(|c| !c.is_ascii_whitespace())
                    .count();
            b.emit_number(num_end)?;
            cur = num_end;
        }
        b.emit_whitespace(np)?;
        pos = np;
    }

    b.finish(BrukerFileKind::Portfolio)
}

struct PortfolioEntry {
    corbaloc: Option<(usize, usize, usize)>,
    path_end: usize,
    name_start: usize,
    name_end: usize,
}

fn parse_portfolio_entry(line: &str) -> Option<PortfolioEntry> {
    let bytes = line.as_bytes();
    let mut i = skip_hws(bytes, 0, bytes.len());
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let q1_open = i + 1;
    let q1_close = line[q1_open..].find('"')? + q1_open;
    let first_quoted = &line[q1_open..q1_close];
    let corbaloc = if let Some(rel) = first_quoted.find("##%") {
        let prefix = &first_quoted[..rel];
        let after_scheme = prefix.strip_prefix("corbaloc:iiop:")?;
        let host_port = after_scheme.strip_suffix("/NMRDataServer")?;
        let (ip, port) = host_port.split_once(':')?;
        if !is_ipv4(ip) || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let ip_start = q1_open + "corbaloc:iiop:".len();
        let ip_end = ip_start + ip.len();
        let port_end = ip_end + 1 + port.len();
        Some((ip_start, ip_end, port_end))
    } else {
        None
    };
    let path_end = q1_close;
    i = skip_hws(bytes, q1_close + 1, bytes.len());
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let q2_open = i + 1;
    let q2_close = line[q2_open..].find('"')? + q2_open;
    let tail = &line[q2_close + 1..];
    let nums: Vec<&str> = tail.split_ascii_whitespace().collect();
    if nums.len() < 2 || !nums.iter().all(|t| is_number_token(t)) {
        return None;
    }
    Some(PortfolioEntry {
        corbaloc,
        path_end,
        name_start: q2_open,
        name_end: q2_close,
    })
}

/// Parses a Bruker 2D projection file (`f1projn`, `f1projp`, `f2projn`, `f2projp`):
/// `<path> <int> <int> <int>`.
pub fn parse_projection(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("projection is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_entry = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_ascii_whitespace().collect();
        if tokens.len() < 4
            || !tokens[tokens.len() - 3..]
                .iter()
                .all(|t| is_number_token(t))
        {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid projection line at byte {pos}"
            )));
        }
        let first_num = tokens[tokens.len() - 3];
        let tail_start = line.rfind(first_num).ok_or_else(|| {
            InstrumentError::InvalidBruker(format!("invalid projection line at byte {pos}"))
        })?;
        let lead = skip_hws(data, pos, le);
        let path_end = rtrim_hws(data, lead, pos + tail_start);
        let path_str = &text[lead..path_end];
        if !is_filesystem_path(path_str) && !is_masked_placeholder(path_str) {
            return Err(InstrumentError::InvalidBruker(format!(
                "projection path is not a filesystem path at byte {lead}"
            )));
        }
        b.emit_whitespace(lead)?;
        b.emit_string(path_end, StringRole::Path)?;
        b.emit_whitespace(pos + tail_start)?;
        b.emit_numeric_array(rtrim_hws(data, pos + tail_start, le))?;
        b.emit_whitespace(np)?;
        saw_entry = true;
        pos = np;
    }

    if !saw_entry {
        return Err(InstrumentError::InvalidBruker(
            "empty projection file".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::Projection)
}

/// Parses a pure numeric list (`difflist`, `baslpnts`, `nuslist`, `automatic`, `t1delay`,
/// `t1elim.txt`, `t1ints.txt`, `t1peaks.txt`, `base_info`, `lists/vc/*`, `lists/vd/*`).
pub fn parse_numeric_list(data: &[u8], kind: BrukerFileKind) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("numeric list is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_num = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let s = skip_hws(data, pos, le);
        let e = rtrim_hws(data, s, le);
        if s < e {
            for tok in text[s..e].split_ascii_whitespace() {
                if !is_number_token(tok) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "non-numeric token '{tok}' in numeric list at byte {pos}"
                    )));
                }
                saw_num = true;
            }
            b.emit_whitespace(s)?;
            b.emit_numeric_array(e)?;
        }
        b.emit_whitespace(np)?;
        pos = np;
    }

    if !saw_num {
        return Err(InstrumentError::InvalidBruker(
            "numeric list contains no numbers".to_owned(),
        ));
    }
    b.finish(kind)
}

/// Parses a Bruker frequency list (`fq1list`, `solvents.f1list`, `lists/f1/*`):
/// header `O <freq>` (or `P`/`B`/`S` mode) followed by numeric lines.
pub fn parse_freq_list(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("freq list is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let (le0, np0) = line_bounds(data, 0);
    let parts: Vec<&str> = text[..le0].split_ascii_whitespace().collect();
    if parts.is_empty()
        || !matches!(parts[0], "O" | "P" | "B" | "S" | "sfo" | "bf" | "HZ")
        || !parts[1..].iter().all(|t| is_number_token(t))
    {
        return Err(InstrumentError::InvalidBruker(
            "freq list invalid header line".to_owned(),
        ));
    }
    let lead0 = skip_hws(data, 0, le0);
    b.emit_whitespace(lead0)?;
    b.emit_fixed(parts[0].as_bytes())?;
    let num_start0 = skip_hws(data, b.pos(), le0);
    let num_end0 = rtrim_hws(data, num_start0, le0);
    if num_start0 < num_end0 {
        b.emit_whitespace(num_start0)?;
        b.emit_numeric_array(num_end0)?;
    }
    b.emit_whitespace(np0)?;
    let mut pos = np0;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let s = skip_hws(data, pos, le);
        let e = rtrim_hws(data, s, le);
        if s < e {
            for tok in text[s..e].split_ascii_whitespace() {
                if !is_number_token(tok) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "non-numeric token '{tok}' in freq list at byte {pos}"
                    )));
                }
            }
            b.emit_whitespace(s)?;
            b.emit_numeric_array(e)?;
        }
        b.emit_whitespace(np)?;
        pos = np;
    }

    b.finish(BrukerFileKind::FreqList)
}

/// Parses a TopSpin SIMFIT text file (`ct1t2.txt`, `dt1t2.txt`, `pt1t2.par`, `ppmt1t2.txt`).
pub fn parse_simfit_text(data: &[u8], kind: BrukerFileKind) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("simfit file is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut expect_dataset_path = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();

        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.bytes().all(|c| c == b'=' || c == b'-') {
            b.emit_rule_chars(np, b"=-")?;
            pos = np;
            continue;
        }
        if expect_dataset_path {
            expect_dataset_path = false;
            let s = skip_hws(data, pos, le);
            let e = rtrim_hws(data, s, le);
            b.emit_whitespace(s)?;
            b.emit_string(e, StringRole::Path)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if let Some(colon_rel) = line.find(':')
            && line[..colon_rel].trim_ascii() == "Dataset"
        {
            let lead = skip_hws(data, pos, le);
            let val_start = skip_hws(data, pos + colon_rel + 1, le);
            let val_end = rtrim_hws(data, val_start, le);
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"Dataset")?;
            b.emit_whitespace(pos + colon_rel)?;
            b.emit_fixed(b":")?;
            if val_start < val_end {
                b.emit_whitespace(val_start)?;
                b.emit_string(val_end, StringRole::Path)?;
                b.emit_whitespace(np)?;
            } else {
                expect_dataset_path = true;
                b.emit_whitespace(np)?;
            }
            pos = np;
            continue;
        }
        if is_filesystem_path(trimmed) || is_masked_placeholder(trimmed) {
            let s = skip_hws(data, pos, le);
            let e = rtrim_hws(data, s, le);
            b.emit_whitespace(s)?;
            b.emit_string(e, StringRole::Path)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed.split_ascii_whitespace().all(is_number_token) {
            let s = skip_hws(data, pos, le);
            let e = rtrim_hws(data, s, le);
            b.emit_whitespace(s)?;
            b.emit_numeric_array(e)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        let s = skip_hws(data, pos, le);
        let e = rtrim_hws(data, s, le);
        if !is_known_simfit_line(&text[s..e]) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unrecognized simfit line at byte {pos}"
            )));
        }
        b.emit_whitespace(s)?;
        b.emit_string(e, StringRole::VendorParam)?;
        b.emit_whitespace(np)?;
        pos = np;
    }

    b.finish(kind)
}

/// Parses a Bruker Shape Tool command file (`*.stc`): `st manipulate "<DatasetName>" <args...>`.
pub fn parse_shape_tool_cmd(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker(".stc file is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_cmd = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        let lead = skip_hws(data, pos, le);
        b.emit_whitespace(lead)?;
        b.emit_fixed(b"st")?;
        let m_start = skip_hws(data, b.pos(), le);
        if m_start == b.pos() {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected .stc command at byte {pos}"
            )));
        }
        b.emit_whitespace(m_start)?;
        b.emit_fixed(b"manipulate")?;
        let q1_pos = skip_hws(data, b.pos(), le);
        if q1_pos == b.pos() || data.get(q1_pos) != Some(&b'"') {
            return Err(InstrumentError::InvalidBruker(format!(
                "missing quoted shape name in .stc at byte {pos}"
            )));
        }
        b.emit_whitespace(q1_pos)?;
        b.emit_fixed(b"\"")?;
        let name_start = b.pos();
        let Some(q2_rel) = text[name_start..le].find('"') else {
            return Err(InstrumentError::InvalidBruker(format!(
                "unterminated quoted shape name in .stc at byte {pos}"
            )));
        };
        let name_end = name_start + q2_rel;
        b.emit_string(name_end, StringRole::DatasetName)?;
        b.emit_fixed(b"\"")?;
        let tail_start = b.pos();
        let tail_end = rtrim_hws(data, tail_start, le);
        let tail = text[tail_start..tail_end].trim_ascii();
        if !tail.split_ascii_whitespace().all(|tok| {
            is_number_token(tok) || matches!(tok, "offs" | "e" | "s" | "b" | "-n" | "-p")
        }) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected .stc arguments at byte {tail_start}"
            )));
        }
        let args_start = skip_hws(data, tail_start, tail_end);
        b.emit_whitespace(args_start)?;
        if args_start < tail_end {
            b.emit_string(tail_end, StringRole::VendorParam)?;
        }
        b.emit_whitespace(np)?;
        saw_cmd = true;
        pos = np;
    }

    if !saw_cmd {
        return Err(InstrumentError::InvalidBruker("empty .stc file".to_owned()));
    }
    b.finish(BrukerFileKind::ShapeToolCmd)
}

/// Parses a Java `.properties` file (`multiplet_options.prop`).
pub fn parse_properties(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker(".prop file is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_kv = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if let Some(cmt) = trimmed.strip_prefix('#') {
            let lead = skip_hws(data, pos, le);
            let cmt_start = skip_hws(data, lead + 1, le);
            let cmt_end = rtrim_hws(data, cmt_start, le);
            let cmt_trim = cmt.trim_ascii();
            if !cmt_trim.is_empty() && !is_ctime_timestamp(cmt_trim) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unrecognized .prop comment at byte {pos}"
                )));
            }
            b.emit_whitespace(lead)?;
            b.emit_fixed(b"#")?;
            b.emit_whitespace(cmt_start)?;
            if cmt_start < cmt_end {
                b.emit_string(cmt_end, StringRole::Timestamp)?;
            }
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        let Some(eq_rel) = line.find('=') else {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid .prop line without '=' at byte {pos}"
            )));
        };
        let lead = skip_hws(data, pos, pos + eq_rel);
        let key_end = rtrim_hws(data, lead, pos + eq_rel);
        let key = &text[lead..key_end];
        let val_start = skip_hws(data, pos + eq_rel + 1, le);
        let val_end = rtrim_hws(data, val_start, le);
        let val = &text[val_start..val_end];
        if !is_known_prop_key(key) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unknown .prop key '{key}' at byte {pos}"
            )));
        }
        b.emit_whitespace(lead)?;
        b.emit_fixed(key.as_bytes())?;
        b.emit_whitespace(pos + eq_rel)?;
        b.emit_fixed(b"=")?;
        b.emit_whitespace(val_start)?;
        if is_number_token(val) {
            b.emit_number(val_end)?;
        } else if matches!(val, "true" | "false") {
            b.emit_fixed(val.as_bytes())?;
        } else {
            return Err(InstrumentError::InvalidBruker(format!(
                "unsupported .prop value '{val}' at byte {val_start}"
            )));
        }
        b.emit_whitespace(np)?;
        saw_kv = true;
        pos = np;
    }

    if !saw_kv {
        return Err(InstrumentError::InvalidBruker(
            "empty .prop file".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::Properties)
}

/// Parses a Bruker `precom.output` pulse-program compiler listing.
pub fn parse_precom_output(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("precom.output is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        if let Some(after) = line.strip_prefix("pulse program: \"")
            && let Some(close_rel) = after.find('"')
        {
            let p_start = pos + "pulse program: \"".len();
            let p_end = p_start + close_rel;
            b.emit_fixed(b"pulse program: \"")?;
            b.emit_string(p_end, StringRole::Path)?;
            b.emit_fixed(b"\"")?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        let s = skip_hws(data, pos, le);
        let e = rtrim_hws(data, s, le);
        if s < e && !is_known_precom_line(&text[s..e]) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected precom.output line at byte {pos}"
            )));
        }
        b.emit_whitespace(s)?;
        if s < e {
            b.emit_string(e, StringRole::VendorParam)?;
        }
        b.emit_whitespace(np)?;
        pos = np;
    }

    b.finish(BrukerFileKind::PrecomOutput)
}

/// Parses a Bruker `watercontent.txt` result file.
pub fn parse_water_content(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data).map_err(|_| {
        InstrumentError::InvalidBruker("watercontent.txt is not valid UTF-8".to_owned())
    })?;
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_water = false;

    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Water Content:") {
            let num = rest.trim_ascii().trim_end_matches('%').trim_ascii();
            if !is_number_token(num) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "non-numeric water content at byte {pos}"
                )));
            }
            saw_water = true;
            b.emit_string(le, StringRole::VendorParam)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if trimmed == "Vol. percentage calculation is based on empirically derived formula" {
            b.emit_string(le, StringRole::VendorHeader)?;
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected watercontent.txt line at byte {pos}"
        )));
    }
    if !saw_water {
        return Err(InstrumentError::InvalidBruker(
            "watercontent.txt missing Water Content line".to_owned(),
        ));
    }
    b.finish(BrukerFileKind::WaterContent)
}

fn is_ctime_timestamp(s: &str) -> bool {
    let toks: Vec<&str> = s.split_ascii_whitespace().collect();
    if !(toks.len() == 5 || toks.len() == 6) {
        return false;
    }
    let valid_day = matches!(
        toks[0],
        "Mon" | "Tue" | "Wed" | "Thu" | "Fri" | "Sat" | "Sun"
    );
    let valid_mon = matches!(
        toks[1],
        "Jan"
            | "Feb"
            | "Mar"
            | "Apr"
            | "May"
            | "Jun"
            | "Jul"
            | "Aug"
            | "Sep"
            | "Oct"
            | "Nov"
            | "Dec"
    );
    let valid_dom = !toks[2].is_empty() && toks[2].bytes().all(|b| b.is_ascii_digit());
    let valid_hms = toks[3].len() == 8
        && toks[3].as_bytes()[2] == b':'
        && toks[3].as_bytes()[5] == b':'
        && toks[3]
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 2 | 5) || b.is_ascii_digit());
    let year = toks[toks.len() - 1];
    let valid_year = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
    let valid_tz = toks.len() == 5 || toks[4] == "CST";
    valid_day && valid_mon && valid_dom && valid_hms && valid_year && valid_tz
}

fn is_valid_vtc_attr(name: &str, val: &str) -> bool {
    let v = val.trim_ascii();
    match name {
        "proportional" | "integral" | "differential" | "selftune" | "min" | "max" | "sensor"
        | "connected_sensors" | "kp" | "ki" | "kd" => is_number_token(v),
        "type" => v == "probehead" || (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())),
        "value" => !v.is_empty() && v.bytes().all(|b| b.is_ascii_hexdigit()),
        "checksum" => v.is_empty() || v.bytes().all(|b| b.is_ascii_hexdigit()),
        "mode" => matches!(v, "on" | "off" | "auto"),
        _ => false,
    }
}

fn is_known_shim_comment(body: &str) -> bool {
    matches!(
        body,
        "Active Shim Gradients" | "Lock Parameter" | "Shim currents"
    ) || is_ctime_timestamp(body)
}

fn is_exact_topshim_line(body: &str) -> bool {
    let parts: Vec<&str> = body.split_ascii_whitespace().collect();
    if parts.len() == 2 && is_shim_coil_name(parts[0]) && is_number_token(parts[1]) {
        return true;
    }
    let norm = parts.join(" ");
    if matches!(
        norm.as_str(),
        "1D Shimming:"
            | "3D Shimming:"
            | "FINE SHIMMING"
            | "FULL SHIMMING"
            | "Parameters:"
            | "Results:"
            | "Shim succeeded"
            | "completed successfully"
            | "completed with failure"
            | "shim changes:"
            | "shim changes: none"
            | "echo time must be reduced"
            | "duration ="
            | "Diverging behaviour detected. Shimming was aborted."
            | "Low S/N encountered. The acquisition parameters will be changed to improve this issue."
            | "NOTE: very poor map quality encountered. You may need to use the CONVCOMP option."
            | "Please increase DURMAX if a better map quality is needed."
            | "Process::setupRCB - RCB ramp not possible with current parameter and shim setting:"
            | "RMSD between target and map above threshold but maximum number of iterations reached. Halting shimming."
            | "Reduce RCB_FRC or increase RCB_TE."
            | "Rejecting all results and reverting to the initial shim state."
            | "Required SINO has not been achieved!"
            | "Using the best result as the final shim state."
            | "Cannot get shim limits: XML file for shim limits is empty. No valid data."
            | "TopShim1D::performShimming -"
            | "TopShim1D::performShimming - TopshimMap1D::setup: no valid data in sample centre"
            | "TopshimData1D::checkRawData - no signal at all"
            | "TopshimData1D::checkRawData - the Z gradient does not work"
            | "TopshimLock::autoLock - could not lock in successfully"
            | "TopshimLock::getLockAndSweepStatus - lock is pending: please fully lock out prior to shimming"
            | "TopshimMap1D::setup: no valid data in sample centre"
            | "TopshimShimSystem::getAndSetShimLimitsFromBsms - Cannot get shim limits:"
    ) {
        return true;
    }
    if let Some(rest) = norm.strip_prefix("Iteration ")
        && let Some((iter_n, tail)) = rest.split_once(": ")
    {
        if !is_digits(iter_n) {
            return false;
        }
        if tail == "Poor final map situation detected (diverging behaviour?). Shimming was aborted."
        {
            return true;
        }
        let Some(after_metric) = tail
            .strip_prefix("FWHM ")
            .or_else(|| tail.strip_prefix("LSQ "))
        else {
            return false;
        };
        return after_metric.split(", ").all(|seg| {
            let Some((k, v)) = seg.split_once('=') else {
                return false;
            };
            matches!(k.trim_ascii(), "Before" | "Target" | "After")
                && v.trim_ascii()
                    .strip_suffix(" Hz")
                    .is_some_and(|n| is_number_token(n.trim_ascii()))
        });
    }
    if let Some(rest) = norm.strip_prefix("Lineshape quality factor (")
        && let Some((mode, tail)) = rest.split_once(") = ")
    {
        let valid_mode = matches!(
            mode,
            "1D spectrum, spinning"
                | "1D spectrum, non-spinning"
                | "3D spectrum, spinning"
                | "3D spectrum, non-spinning"
        );
        if !valid_mode {
            return false;
        }
        if is_number_token(tail) {
            return true;
        }
        if let Some((q, fwhm)) = tail.split_once(" Hz (FWHM = ")
            && let Some(fwhm_num) = fwhm.strip_suffix(" Hz)")
        {
            return is_number_token(q.trim_ascii()) && is_number_token(fwhm_num.trim_ascii());
        }
        return false;
    }
    if let Some(rest) = norm.strip_prefix("NOTE: No ")
        && let Some((n1, rest2)) = rest
            .split_once(" B1-profile found. Optimizing shimming as if for NMR nucleus = ")
            .or_else(|| {
                rest.split_once(" B0-profile found. Optimizing shimming as if for NMR nucleus = ")
            })
    {
        return in_closed_set(VENDOR_NUCLEI, n1) && in_closed_set(VENDOR_NUCLEI, rest2);
    }
    if let Some(rest) = norm
        .strip_prefix("WARNING: Significant offset encountered (> ")
        .and_then(|s| {
            s.strip_suffix(" ppm) that may affect TopShim. Please ensure that your O1P is correct.")
        })
    {
        return is_number_token(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("ControlTopSpin::waitForThisEvent - ")
        .and_then(|s| s.strip_suffix(" sec"))
        && let Some((ev, secs)) = rest.split_once(" : timeout after ")
    {
        return matches!(
            ev,
            "acquisition completed" | "autolock finished" | "locked in"
        ) && is_number_token(secs);
    }
    if let Some(rest) = norm
        .strip_prefix("TopShim1D::performShimming - MapMeasure::waitForEvent line ")
        .and_then(|s| s.strip_suffix(": TopshimWaitForEvent failed"))
    {
        return is_digits(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("TopShim1D::performShimming - Topshim1D::measureB0Maps")
        .and_then(|s| s.strip_suffix(':'))
        && let Some((map_n, iter_n)) = rest.split_once(" failed during iteration ")
    {
        return is_digits(map_n) && is_digits(iter_n);
    }
    if let Some(rest) = norm.strip_prefix("command = topshim") {
        return rest.split_ascii_whitespace().all(|tok| {
            matches!(
                tok,
                "1d" | "3d"
                    | "optsolvent"
                    | "tunea"
                    | "tuneaoff"
                    | "rga"
                    | "lockoff"
                    | "ss"
                    | "1h"
                    | "2h"
            ) || tok
                .strip_prefix("ordmax=")
                .or_else(|| tok.strip_prefix("o1p="))
                .or_else(|| tok.strip_prefix("selwid="))
                .is_some_and(is_number_token)
                || tok
                    .strip_prefix("coil=")
                    .is_some_and(|n| in_closed_set(VENDOR_NUCLEI, n))
                || tok
                    .strip_prefix("solvent=")
                    .is_some_and(|s| in_closed_set(VENDOR_SOLVENTS, s))
        });
    }
    if let Some(rest) = norm.strip_prefix("date = ") {
        return is_jcamp_date(rest);
    }
    if let Some(rest) = norm.strip_prefix("time = ") {
        return is_jcamp_time(rest);
    }
    if let Some(rest) = norm.strip_prefix("duration = ") {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return matches!(toks.as_slice(), [s, "sec"] if is_digits(s))
            || matches!(toks.as_slice(), [m, "min", s, "sec"] if is_digits(m) && is_digits(s));
    }
    if let Some(rest) = norm.strip_prefix("finished ") {
        return is_ctime_timestamp(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("nucleus optimised for = ")
        .or_else(|| norm.strip_prefix("shim nucleus = "))
    {
        return in_closed_set(VENDOR_NUCLEI, rest);
    }
    if let Some(rest) = norm
        .strip_prefix("o1p (from lock) = ")
        .or_else(|| norm.strip_prefix("o1p (set) = "))
        .or_else(|| norm.strip_prefix("selective excitation width = "))
        .and_then(|s| s.strip_suffix(" ppm"))
    {
        return is_number_token(rest);
    }
    if let Some(rest) = norm.strip_prefix("version = topshim ") {
        return is_dotted_digits(rest);
    }
    false
}

fn is_valid_adc_text(tag: &str, val: &str) -> bool {
    match tag {
        "summary" => matches!(
            val,
            "Optimal performance achieved" | "Suboptimal performance achieved"
        ),
        "utcDate" => {
            !val.is_empty()
                && val
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'.' | b'T' | b'Z'))
        }
        "adcOverflow" => matches!(val, "yes" | "no" | "0" | "1"),
        "adcModulationPercent"
        | "numScan"
        | "numExp"
        | "adcModulation"
        | "maxAdcModulation"
        | "minAdcModulation" => is_number_token(val),
        _ => false,
    }
}

fn is_iso_datetime_token(val: &str) -> bool {
    val.len() >= 10
        && val.as_bytes()[4] == b'-'
        && val.as_bytes()[7] == b'-'
        && val.bytes().all(|b| {
            b.is_ascii_digit() || matches!(b, b'-' | b'T' | b':' | b'.' | b'+' | b'Z' | b' ')
        })
}

fn is_valid_peak_pick_details(val: &str) -> bool {
    val.split(',').all(|part| {
        let Some((k, v)) = part.trim_ascii().split_once('=') else {
            return false;
        };
        if !matches!(k.trim_ascii(), "F1" | "F2" | "MI" | "MAXI" | "PC" | "CY") {
            return false;
        }
        let num = v
            .trim_ascii()
            .trim_end_matches("ppm")
            .trim_end_matches("cm")
            .trim_end_matches("Hz")
            .trim_ascii();
        is_number_token(num)
    })
}

fn is_known_region_comment(body: &str) -> bool {
    if matches!(body, "regions in PPM") {
        return true;
    }
    if let Some(rest) = body.strip_prefix("for region ") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }
    body.split_ascii_whitespace().all(|tok| {
        matches!(
            tok,
            "low" | "high" | "field" | "mi" | "maxi" | "bias" | "slope"
        )
    })
}

fn is_known_multiplet_header(body: &str) -> bool {
    matches!(
        body,
        "TOPSPIN Multiplet Table"
            | "TOPSPIN Daisy Multiplet Table"
            | "TOPSPIN Molecule to PPM ranges correlations"
    ) || body
        .split_ascii_whitespace()
        .eq(["Start", "[PPM]", "End", "[PPM]", "Atom", "Numbers"])
}

fn is_valid_multiplet_row(line: &str) -> bool {
    line.split_ascii_whitespace().all(|tok| {
        is_number_token(tok)
            || tok.bytes().all(|b| b == b'-' || b == b'=')
            || matches!(
                tok,
                "1D" | "2D"
                    | "TopSPIN"
                    | "Multiplet"
                    | "Table"
                    | "Number"
                    | "[Hz]"
                    | "[ppm]"
                    | "Shift"
                    | "J"
                    | "M"
                    | "Connection"
                    | "Identifier"
                    | "Lines"
                    | "Position"
                    | "s"
                    | "d"
                    | "t"
                    | "q"
                    | "m"
                    | "dd"
                    | "dt"
                    | "td"
                    | "ddd"
                    | "br"
                    | "Hz"
                    | "ppm"
            )
    })
}

fn is_known_parm_key(key: &str) -> bool {
    matches!(
        key,
        "EXPNO"
            | "PROCNO"
            | "Date_"
            | "Time"
            | "TD"
            | "NS"
            | "DS"
            | "SWH"
            | "FIDRES"
            | "AQ"
            | "RG"
            | "DW"
            | "DE"
            | "TE"
            | "D1"
            | "TD0"
            | "SFO1"
            | "NUC1"
            | "P1"
            | "PLW1"
            | "SI"
            | "SF"
            | "WDW"
            | "SSB"
            | "LB"
            | "GB"
            | "PC"
    )
}

fn is_valid_parm_value(key: &str, val: &str) -> bool {
    let parts: Vec<&str> = val.split_ascii_whitespace().collect();
    if parts.len() == 2
        && is_number_token(parts[0])
        && matches!(
            parts[1],
            "Hz" | "MHz" | "sec" | "usec" | "msec" | "K" | "W" | "dB" | "h" | "ppm" | "cm"
        )
    {
        return true;
    }
    match key {
        "NUC1" => in_closed_set(VENDOR_NUCLEI, val),
        "WDW" => matches!(val, "EM" | "GM" | "SINE" | "QSINE" | "no" | "TRAP" | "TRAF"),
        _ => false,
    }
}

fn is_known_simfit_line(line: &str) -> bool {
    let toks: Vec<&str> = line.split_ascii_whitespace().collect();
    let norm = toks.join(" ");
    if matches!(
        norm.as_str(),
        "SIMFIT RESULTS"
            | "AREA fit :"
            | "AREA fit : Diffusion : Variable Gradient :"
            | "INTENSITY fit :"
            | "INTENSITY fit : Diffusion : Variable Gradient :"
            | "Start"
            | "eliminated"
            | "Point Gradient Expt Calc Difference"
            | "tau ppm integral intensity"
            | "I=I[0]*exp(-D*SQR(2*PI*gamma*Gi*LD)*(BD-LD/3)*1e4)"
            | "I[t]= P*exp(-t/T1)"
            | "I[t]= P*exp(-t/T2)"
            | "I[t]=I[0]+P*exp(-t/T1)"
            | "I[t]=I[0]+P*exp(-t/T2)"
    ) {
        return true;
    }
    if toks.len() >= 2
        && is_number_token(toks[0].trim_end_matches(['s', 'm', 'u']))
        && toks[1..]
            .iter()
            .all(|t| is_number_token(t) || *t == "eliminated")
    {
        return true;
    }
    if let Some(rest) = norm.strip_prefix("Converged after ")
        && let Some(n) = rest.strip_suffix(" iterations!")
    {
        return is_digits(n);
    }
    if let Some(rest) = norm.strip_prefix("Results Comp. ") {
        return is_digits(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("Big Delta = ")
        .or_else(|| norm.strip_prefix("Little Delta = "))
        .or_else(|| norm.strip_prefix("T1 = "))
        .or_else(|| norm.strip_prefix("T2 = "))
    {
        return is_number_token(rest.trim_end_matches(['s', 'm', 'u']));
    }
    if let Some(rest) = norm.strip_prefix("Diff Con. = ") {
        return is_number_token(rest.strip_suffix(" m2/s").unwrap_or(rest));
    }
    if let Some(rest) = norm
        .strip_prefix("Gamma = ")
        .and_then(|s| s.strip_suffix(" Hz/G"))
    {
        return is_number_token(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("I[0] = ")
        .or_else(|| norm.strip_prefix("P = "))
        .or_else(|| norm.strip_prefix("RSS = "))
        .or_else(|| norm.strip_prefix("SD = "))
    {
        return is_number_token(rest);
    }
    if let Some(rest) = norm.strip_prefix("Peak ")
        && let Some((n, tail)) = rest.split_once(" at ")
        && let Some(ppm) = tail.strip_suffix(" ppm")
    {
        return is_digits(n) && is_number_token(ppm);
    }
    if let Some(rest) = norm.strip_prefix("Region ")
        && let Some((n, tail)) = rest.split_once(" from ")
        && let Some((a, b)) = tail.strip_suffix(" ppm").and_then(|s| s.split_once(" to "))
    {
        return is_digits(n) && is_number_token(a) && is_number_token(b);
    }
    if let Some((n, rest)) = norm.split_once(" points for Integral ")
        && let Some((id, tail)) = rest.split_once(", Integral Region from ")
        && let Some((a, b)) = tail.strip_suffix(" ppm").and_then(|s| s.split_once(" to "))
    {
        return is_digits(n) && is_digits(id) && is_number_token(a) && is_number_token(b);
    }
    if let Some((n, rest)) = norm.split_once(" points for Peak ")
        && let Some((id, tail)) = rest
            .split_once(", Peak Point = ")
            .or_else(|| rest.split_once(", Peak Point at "))
        && let Some(ppm) = tail.strip_suffix(" ppm")
    {
        return is_digits(n) && is_digits(id) && is_number_token(ppm);
    }
    false
}

fn is_known_prop_key(key: &str) -> bool {
    matches!(
        key,
        "intensityTolerance"
            | "ticks"
            | "treeform"
            | "createSinglets"
            | "maxMultiplicity"
            | "couplingTolerance"
            | "distanceLines"
            | "mol2dWidth"
            | "captureRange"
            | "driftRange"
            | "mol2dX"
            | "minDeltaJ"
            | "mol2dY"
            | "maxJ"
            | "minIntensity"
            | "labelsVertical"
            | "mol2dHeight"
    )
}

fn is_known_precom_line(line: &str) -> bool {
    if line.bytes().all(|b| b == b'=' || b == b'-') {
        return true;
    }
    let toks: Vec<&str> = line.split_ascii_whitespace().collect();
    let norm = toks.join(" ");
    if matches!(
        norm.as_str(),
        "label list:" | "line no. pc label" | "file list:" | "filename actlineno offset" | "end"
    ) {
        return true;
    }
    if let Some(rest) = norm.strip_prefix("dur")
        && let Some((a, b)) = rest.split_once(" == line ")
    {
        return is_digits(a) && is_digits(b);
    }
    if let Some(rest) = norm
        .strip_prefix("phase program no. ")
        .and_then(|s| s.strip_suffix(':'))
    {
        return is_digits(rest);
    }
    if let Some(rest) = norm.strip_prefix("Fraction: ") {
        return is_number_token(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("Increment: ")
        .and_then(|s| s.strip_suffix(" degrees"))
        && let Some((hex, deg)) = rest.split_once(" = ")
    {
        return is_hex_prefixed(hex) && is_number_token(deg);
    }
    if let Some(rest) = norm.strip_suffix(" degrees")
        && let Some((idx_colon, eq_part)) = rest.split_once(' ')
        && let Some(idx) = idx_colon.strip_suffix(':')
        && let Some((a, b)) = eq_part.split_once(" = ")
    {
        return is_digits(idx) && is_number_token(a) && is_number_token(b);
    }
    if toks.len() == 3 && is_digits(toks[0]) && is_hex_prefixed(toks[1]) && is_digits(toks[2]) {
        return true;
    }
    if matches!(toks.as_slice(), ["pp_ipso", a, b] if is_digits(a) && is_digits(b))
        || matches!(toks.as_slice(), ["pp_ipso", "dc-measurement", a, b] if is_digits(a) && is_digits(b))
    {
        return true;
    }
    if let Some(rest) = norm.strip_prefix("fixdel(")
        && let Some((dur, tail)) = rest.split_once(" usec)")
    {
        return is_number_token(dur) && tail.split_ascii_whitespace().all(is_precom_opcode_token);
    }
    if let Some(first) = toks.first()
        && first.strip_prefix('d').is_some_and(is_digits)
    {
        return toks[1..].iter().copied().all(is_precom_opcode_token);
    }
    if let Some(rest) = line.strip_prefix("'pp_ipso': line ")
        && let Some((lhs, rhs)) = rest.split_once("--->")
    {
        let lhs_norm: String = lhs.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        let valid_lhs = is_digits(&lhs_norm)
            || lhs_norm
                .split_once(", macro dc-measurement ")
                .is_some_and(|(a, b)| is_digits(a) && is_digits(b));
        return valid_lhs && is_known_pp_ipso_body(rhs.trim_ascii());
    }
    false
}

fn is_precom_opcode_token(tok: &str) -> bool {
    is_number_token(tok)
        || is_hex_prefixed(tok)
        || tok.strip_suffix(':').is_some_and(|base| {
            is_digits(base)
                || base.starts_with("clrNmr")
                || base.starts_with("setNmr")
                || base.starts_with("clrRcp")
                || base.starts_with("setRcp")
        })
        || tok
            .strip_prefix('#')
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(is_digits)
        || tok
            .strip_prefix("phase(")
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(','))
            .is_some_and(|(a, b)| is_digits(a) && is_digits(b))
        || tok
            .strip_prefix('l')
            .or_else(|| tok.strip_prefix("esc"))
            .or_else(|| tok.strip_prefix("ze"))
            .or_else(|| tok.strip_prefix("eos"))
            .is_some_and(is_digits)
        || matches!(
            tok,
            "EVENT-EOSZ"
                | "channel"
                | "DO"
                | "Dwell"
                | "off"
                | "loop"
                | "to"
                | "'pp_ipso':"
                | "line"
                | "times"
                | "ns"
                | "(ns+ds)"
                | "phase"
                | "reset"
                | "set"
                | "O1"
                | "from"
                | "list"
                | "via"
                | "ptr"
                | "INC(freqlist"
                | "RES(freqlist"
                | "ADCGO"
                | "RCU"
                | "SY"
                | "receive"
                | "SYNCRCU"
                | "CW"
        )
}

fn is_known_pp_ipso_body(body: &str) -> bool {
    let norm: String = body.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        norm.as_str(),
        "" | "dccorr"
            | "\"anavpt = 512\" ;number of averaged points per data point"
            | "\"d0 = 500u\""
            | "\"d3 = d1-10u\""
            | "\"l1 = td/2\""
            | "; wobble pulseprogram for IPSO spectrometer -*-pulsprog-*-"
            | "define list <frequency> FQ1=<$FQ1LIST>"
            | "1u do:f2"
            | "1u reset12:f1 reset12:f2"
            | "5u setrtp1^0 ; disable dwell"
            | "10u setrtp1^5 ; reset RGP bit"
            | "5u setrtp1|0 FQ1.inc ; enable dwell, increment frequency counter"
            | "d0"
            | "d3"
            | "d0 setfrtp2^1"
            | "d0 setnmr0^1 ; switch off NCO 1"
            | "d0 setnmr0|1 cw:f2 ; switch on NCO 1 of SGU 2"
            | "exit ; exit pulse program"
            | "lo to 2 times l1 ; loop to 2 td/2 times"
            | "rcyc=1 ; repeat scan"
            | "ze"
            | "d0 adc ph0 syrec ; start adc"
            | "9u setrtp1^1 ; reset interleave increment"
            | "1u setrtp1|5 ; set AUTO RGP bit"
            | "; 3u setnmr3 0x0"
            | "; 3u setnmr3 0xfffffff ; TRIGGER"
            | "2 1u FQ1(receive):f1 FQ1:f2 ; load new frequency"
            | "1 d0 FQ1.res ; reset frequency list"
    ) || norm.starts_with("; $Id: pp_ipso,v ")
        && norm.ends_with(" Bruker Biospin GmbH;")
        && norm.split_ascii_whitespace().all(|t| {
            matches!(
                t,
                ";" | "$Id:" | "pp_ipso,v" | "ge" | "Exp" | "$(C)" | "Bruker" | "Biospin" | "GmbH;"
            ) || is_dotted_digits(t)
                || t.split('/').all(is_digits)
                || t.split(':').all(is_digits)
        })
}
