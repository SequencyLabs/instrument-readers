//! Byte-complete parser for Bruker TopSpin JCAMP-DX parameter files, waveform/gradient tables,
//! relaxation `.dx` files, and `audita.txt` / `auditp.txt` audit trails.

use crate::bruker::constants::{
    self, VENDOR_AUDIT_PROCESSES, VENDOR_AUNM, VENDOR_AUNMP, VENDOR_CPDPRG, VENDOR_LAYOUTS,
    VENDOR_NUCLEI, VENDOR_PULPROGS, VENDOR_SHAPE_PARAMETERS, VENDOR_SHAPES, VENDOR_SOLVENTS,
    VENDOR_SREGLST, in_closed_set,
};
use crate::bruker::types::{BrukerFileKind, ParsedBrukerFile, SpanBuilder, StringRole};
use crate::error::{InstrumentError, Result};

/// Parses a Bruker JCAMP-DX parameter file, shape/gradient file, `.dx` file, or audit trail.
pub fn parse_jcamp_file(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("JCAMP file is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    let mut is_audit = false;
    let mut pos = 0usize;

    while pos < data.len() {
        let (line_end, next_pos) = line_bounds(data, pos);
        let line = &text[pos..line_end];

        if line.is_empty() || line.bytes().all(|c| c == b' ' || c == b'\t') {
            b.emit_whitespace(next_pos)?;
            pos = next_pos;
            continue;
        }

        if line.starts_with("$$") {
            parse_dollar_comment(&mut b, text, pos, line_end, next_pos)?;
            pos = next_pos;
            continue;
        }

        if line.starts_with("##") {
            let after_hashes = pos + 2;
            let rest = &text[after_hashes..line_end];
            if rest.trim_ascii() == "END" {
                b.emit_fixed(b"##")?;
                let end_start = skip_hws(data, b.pos(), line_end);
                b.emit_whitespace(end_start)?;
                b.emit_fixed(b"END")?;
                b.emit_whitespace(next_pos)?;
                pos = next_pos;
                continue;
            }
            let Some(eq_rel) = rest.find('=') else {
                return Err(InstrumentError::InvalidBruker(format!(
                    "malformed JCAMP record without '=' at byte {pos}"
                )));
            };
            let key_raw = rest[..eq_rel].trim_ascii();
            let val_start = after_hashes + eq_rel + 1;
            let val_ws_end = skip_hws(data, val_start, line_end);

            if key_raw == "AUDIT TRAIL" {
                is_audit = true;
                parse_audit_trail_header_and_entries(
                    &mut b, text, data, val_ws_end, line_end, next_pos,
                )?;
                pos = b.pos();
                continue;
            }

            if key_raw == "END" {
                parse_end_line(&mut b, text, data, val_ws_end, line_end, next_pos)?;
                pos = next_pos;
                continue;
            }

            if matches!(key_raw, "XYPOINTS" | "XYDATA") {
                parse_xy_block(&mut b, text, data, key_raw, val_ws_end, line_end, next_pos)?;
                pos = b.pos();
                continue;
            }

            if let Some(param) = key_raw.strip_prefix('$') {
                parse_private_param(&mut b, text, data, param, val_ws_end, line_end, next_pos)?;
                pos = b.pos();
                continue;
            }

            parse_standard_ldr(&mut b, text, data, key_raw, val_ws_end, line_end, next_pos)?;
            pos = b.pos();
            continue;
        }

        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected JCAMP line at byte {pos}"
        )));
    }

    let kind = if is_audit {
        BrukerFileKind::AuditTrail
    } else {
        BrukerFileKind::Jcamp
    };
    b.finish(kind)
}

/// Parses a standalone audit trail fragment without a `##TITLE=` header, such as an audit
/// entry tuple or a timestamped `by user '...'` entry.
pub fn parse_standalone_audit(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = std::str::from_utf8(data)
        .map_err(|_| InstrumentError::InvalidBruker("audit file is not valid UTF-8".to_owned()))?;
    let mut b = SpanBuilder::new(data);
    parse_audit_entries(&mut b, text, data, 0)?;
    b.finish(BrukerFileKind::AuditTrail)
}

fn emit_jcamp_key_header(
    b: &mut SpanBuilder<'_>,
    data: &[u8],
    key_raw: &str,
    val_ws_end: usize,
) -> Result<()> {
    b.emit_fixed(b"##")?;
    let key_start = skip_hws(data, b.pos(), val_ws_end);
    b.emit_whitespace(key_start)?;
    b.emit_fixed(key_raw.as_bytes())?;
    let eq_pos = skip_hws(data, b.pos(), val_ws_end);
    b.emit_whitespace(eq_pos)?;
    b.emit_fixed(b"=")?;
    b.emit_whitespace(val_ws_end)
}

fn emit_private_key_header(
    b: &mut SpanBuilder<'_>,
    data: &[u8],
    param: &str,
    val_ws_end: usize,
) -> Result<()> {
    b.emit_fixed(b"##")?;
    let key_start = skip_hws(data, b.pos(), val_ws_end);
    b.emit_whitespace(key_start)?;
    b.emit_fixed(b"$")?;
    b.emit_fixed(param.as_bytes())?;
    let eq_pos = skip_hws(data, b.pos(), val_ws_end);
    b.emit_whitespace(eq_pos)?;
    b.emit_fixed(b"=")?;
    b.emit_whitespace(val_ws_end)
}

fn emit_array_spec(b: &mut SpanBuilder<'_>, data: &[u8], after_spec: usize) -> Result<()> {
    b.emit_fixed(b"(")?;
    let s1 = skip_hws(data, b.pos(), after_spec);
    b.emit_whitespace(s1)?;
    let e1 = s1
        + data[s1..after_spec]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
    b.emit_number(e1)?;
    let d1 = skip_hws(data, b.pos(), after_spec);
    b.emit_whitespace(d1)?;
    b.emit_fixed(b"..")?;
    let s2 = skip_hws(data, b.pos(), after_spec);
    b.emit_whitespace(s2)?;
    let e2 = s2
        + data[s2..after_spec]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
    b.emit_number(e2)?;
    let close = skip_hws(data, b.pos(), after_spec);
    b.emit_whitespace(close)?;
    b.emit_fixed(b")")?;
    b.emit_whitespace(after_spec)
}

fn emit_inline_comment(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    cmt_start: usize,
    line_end: usize,
) -> Result<()> {
    b.emit_whitespace(cmt_start)?;
    b.emit_fixed(b"$$")?;
    let body_start = skip_hws(data, b.pos(), line_end);
    b.emit_whitespace(body_start)?;
    let body_end = rtrim_hws(data, body_start, line_end);
    let body = &text[body_start..body_end];
    if !is_known_inline_comment(body) {
        return Err(InstrumentError::InvalidBruker(format!(
            "unrecognized inline JCAMP comment at byte {cmt_start}"
        )));
    }
    b.emit_fixed(body.as_bytes())
}

fn parse_end_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    val_start: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    emit_jcamp_key_header(b, data, "END", val_start)?;
    let rest_end = rtrim_hws(data, val_start, line_end);
    if val_start < rest_end {
        if !text[val_start..rest_end].starts_with("$$") {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected trailing content on ##END= at byte {val_start}"
            )));
        }
        emit_inline_comment(b, text, data, val_start, rest_end)?;
    }
    b.emit_whitespace(next_pos)
}

fn parse_dollar_comment(
    b: &mut SpanBuilder<'_>,
    text: &str,
    pos: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    b.emit_fixed(b"$$")?;
    let body_start = skip_hws(text.as_bytes(), pos + 2, line_end);
    let body_end = rtrim_hws(text.as_bytes(), body_start, line_end);
    if body_start == body_end {
        return b.emit_whitespace(next_pos);
    }
    let body = &text[body_start..body_end];

    if let Some((ts_len, login_rel)) = parse_stamp_parts(body) {
        b.emit_whitespace(body_start)?;
        b.emit_string(body_start + ts_len, StringRole::Timestamp)?;
        b.emit_whitespace(body_start + login_rel)?;
        b.emit_string(body_end, StringRole::LoginStamp)?;
        return b.emit_whitespace(next_pos);
    }

    if let Some(after_proc) = body.strip_prefix("process")
        && (after_proc.is_empty() || after_proc.starts_with(' ') || after_proc.starts_with('\t'))
    {
        b.emit_whitespace(body_start)?;
        b.emit_fixed(b"process")?;
        let proc_start = skip_hws(text.as_bytes(), body_start + 7, body_end);
        b.emit_whitespace(proc_start)?;
        b.emit_string(body_end, StringRole::Path)?;
        return b.emit_whitespace(next_pos);
    }

    if is_filesystem_path(body) || is_masked_placeholder(body) {
        b.emit_whitespace(body_start)?;
        b.emit_string(body_end, StringRole::Path)?;
        return b.emit_whitespace(next_pos);
    }

    if matches!(
        body,
        "hash MD5" | "(NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)"
    ) {
        b.emit_whitespace(body_start)?;
        b.emit_fixed(body.as_bytes())?;
        return b.emit_whitespace(next_pos);
    }

    if is_md5_spaced_hex(body) {
        b.emit_whitespace(body_start)?;
        b.emit_numeric_array(body_end)?;
        return b.emit_whitespace(next_pos);
    }

    Err(InstrumentError::InvalidBruker(format!(
        "unrecognized JCAMP $$ comment at byte {pos}"
    )))
}

fn parse_standard_ldr(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    key: &str,
    val_start: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    if key == "OWNER" {
        let val_end = rtrim_hws(data, val_start, line_end);
        let val = &text[val_start..val_end];
        emit_jcamp_key_header(b, data, "OWNER", val_start)?;
        if val.starts_with('<') && val.ends_with('>') && val.len() >= 2 {
            b.emit_fixed(b"<")?;
            b.emit_string(val_end - 1, StringRole::Owner)?;
            b.emit_fixed(b">")?;
        } else {
            b.emit_string(val_end, StringRole::Owner)?;
        }
        return b.emit_whitespace(next_pos);
    }

    let (val_end, inline_cmt_start) = split_inline_comment(text, val_start, line_end);
    let val_end = rtrim_hws(data, val_start, val_end);
    let val = &text[val_start..val_end];

    match key {
        "TITLE" => {
            emit_jcamp_key_header(b, data, key, val_start)?;
            if is_known_vendor_title(val) {
                b.emit_string(val_end, StringRole::VendorHeader)?;
            } else if is_filesystem_path(val) || is_masked_placeholder(val) {
                b.emit_string(val_end, StringRole::Path)?;
            } else {
                b.emit_string(val_end, StringRole::SampleTitle)?;
            }
        }
        "JCAMPDX" | "JCAMP-DX" => {
            if !matches!(
                val,
                "5.0" | "5.00" | "5.01" | "6.0" | "5.00 Bruker JCAMP library"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unsupported ##{key}= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::VendorHeader)?;
        }
        "DATATYPE" | "DATA TYPE" => {
            if !matches!(
                val,
                "Parameter Values" | "Audit trail" | "Relaxation Data" | "LINK" | "Shape Data"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unsupported ##{key}= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::VendorHeader)?;
        }
        "ORIGIN" => {
            if !matches!(
                val,
                "Bruker BioSpin GmbH & Co. KG"
                    | "Bruker BioSpin GmbH"
                    | "Bruker BioSpin AG"
                    | "Bruker Analytik GmbH"
            ) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unsupported ##ORIGIN= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::VendorHeader)?;
        }
        "XUNITS" => {
            if !matches!(val, "G/cm" | "sec" | "ppm" | "Hz" | "s" | "ms") {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unsupported ##XUNITS= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::VendorHeader)?;
        }
        "YUNITS" => {
            if !matches!(val, "a.u." | "ARBITRARY UNITS" | "%" | "INTENSITY") {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unsupported ##YUNITS= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::VendorHeader)?;
        }
        "SHAPE_EXMODE" | "SHAPE_TYPE" | "SHAPE_PARAMETERS" => {
            if !is_known_shape_header(key, val) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "unsupported ##{key}= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::VendorHeader)?;
        }
        "DATE" => {
            if !is_jcamp_date(val) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "invalid ##DATE= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::Timestamp)?;
        }
        "TIME" => {
            if !is_jcamp_time(val) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "invalid ##TIME= value '{val}' at byte {val_start}"
                )));
            }
            emit_jcamp_key_header(b, data, key, val_start)?;
            b.emit_string(val_end, StringRole::Timestamp)?;
        }
        "NPOINTS" | "BLOCKS" | "MINX" | "MAXX" | "MINY" | "MAXY" | "FIRSTX" | "LASTX"
        | "XFACTOR" | "YFACTOR" | "SHAPE_BWFAC" | "SHAPE_INTEGFAC" | "SHAPE_REFPW"
        | "SHAPE_TOTROT" => {
            emit_jcamp_key_header(b, data, key, val_start)?;
            if !val.is_empty() {
                if !is_number_token(val) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "expected numeric value for ##{key}= at byte {val_start}"
                    )));
                }
                b.emit_number(val_end)?;
            }
        }
        _ => {
            return Err(InstrumentError::InvalidBruker(format!(
                "unknown JCAMP header key ##{key}= at byte {}",
                b.pos()
            )));
        }
    }

    if let Some(cmt) = inline_cmt_start {
        emit_inline_comment(b, text, data, cmt, line_end)?;
    }
    b.emit_whitespace(next_pos)
}

fn parse_private_param(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    param: &str,
    val_start: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    if !constants::is_known_jcamp_key(param) {
        return Err(InstrumentError::InvalidBruker(format!(
            "unknown JCAMP parameter ##${param}= at byte {}",
            b.pos()
        )));
    }

    let val_end = rtrim_hws(data, val_start, line_end);
    let val = &text[val_start..val_end];

    if val.is_empty() {
        emit_private_key_header(b, data, param, val_start)?;
        return b.emit_whitespace(next_pos);
    }

    if let Some(after_spec_rel) = array_spec_end(val) {
        return parse_jcamp_array(
            b,
            text,
            data,
            param,
            val_start,
            val_start + after_spec_rel,
            line_end,
            next_pos,
        );
    }

    if val.starts_with('<') {
        return parse_angle_scalar(b, text, data, param, val_start, line_end, next_pos);
    }

    if matches!(val, "yes" | "no") {
        emit_private_key_header(b, data, param, val_start)?;
        b.emit_fixed(val.as_bytes())?;
        return b.emit_whitespace(next_pos);
    }

    if is_number_token(val) {
        emit_private_key_header(b, data, param, val_start)?;
        b.emit_number(val_end)?;
        return b.emit_whitespace(next_pos);
    }

    let role = classify_private_string_key(param, val).ok_or_else(|| {
        InstrumentError::InvalidBruker(format!(
            "unknown JCAMP bare string key ##${param}= at byte {val_start}"
        ))
    })?;
    emit_private_key_header(b, data, param, val_start)?;
    b.emit_string(val_end, role)?;
    b.emit_whitespace(next_pos)
}

fn parse_angle_scalar(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    param: &str,
    val_start: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    let inner_start = val_start + 1;
    let val_end = rtrim_hws(data, val_start, line_end);
    if val_end > val_start + 1 && data[val_end - 1] == b'>' {
        let inner_end = val_end - 1;
        let inner = &text[inner_start..inner_end];
        emit_private_key_header(b, data, param, val_start)?;
        b.emit_fixed(b"<")?;
        if !inner.is_empty() {
            let role = classify_private_string_key(param, inner).ok_or_else(|| {
                InstrumentError::InvalidBruker(format!(
                    "disallowed JCAMP string value for ##${param}= at byte {val_start}"
                ))
            })?;
            b.emit_string(inner_end, role)?;
        }
        b.emit_fixed(b">")?;
        return b.emit_whitespace(next_pos);
    }

    let role = classify_private_string_key(param, "").ok_or_else(|| {
        InstrumentError::InvalidBruker(format!(
            "unknown multiline JCAMP string key ##${param}= at byte {val_start}"
        ))
    })?;
    if !role.is_masked() {
        return Err(InstrumentError::InvalidBruker(format!(
            "unmasked multiline JCAMP key ##${param}= at byte {val_start}"
        )));
    }
    emit_private_key_header(b, data, param, val_start)?;
    b.emit_fixed(b"<")?;
    let mut cur = inner_start;
    let mut cur_line_end = line_end;
    let mut cur_next = next_pos;

    loop {
        if let Some(gt_rel) = text[cur..cur_line_end].find('>') {
            let gt_pos = cur + gt_rel;
            let after_gt = text[gt_pos + 1..cur_line_end].trim_ascii();
            if !after_gt.is_empty() {
                return Err(InstrumentError::InvalidBruker(format!(
                    "trailing content after '>' in ##${param}= at byte {gt_pos}"
                )));
            }
            b.emit_string(gt_pos, role)?;
            b.emit_fixed(b">")?;
            return b.emit_whitespace(cur_next);
        }
        b.emit_string(cur_line_end, role)?;
        b.emit_whitespace(cur_next)?;
        cur = cur_next;
        if cur >= data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "unterminated '<' in ##${param}= starting at byte {val_start}"
            )));
        }
        let (le, np) = line_bounds(data, cur);
        if text[cur..le].starts_with("##") {
            return Err(InstrumentError::InvalidBruker(format!(
                "unterminated '<' in ##${param}= before next record at byte {cur}"
            )));
        }
        cur_line_end = le;
        cur_next = np;
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_jcamp_array(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    param: &str,
    val_start: usize,
    after_spec: usize,
    first_line_end: usize,
    first_next_pos: usize,
) -> Result<()> {
    let mut pos = after_spec;
    let mut line_end = first_line_end;
    let mut next_pos = first_next_pos;

    let mut is_string_array = false;
    let mut scan_pos = after_spec;
    let mut scan_le = first_line_end;
    let mut scan_np = first_next_pos;
    loop {
        let seg = text[scan_pos..scan_le].trim_ascii();
        if !seg.is_empty() {
            is_string_array = seg.starts_with('<');
            break;
        }
        if scan_np >= data.len() {
            break;
        }
        let (le, np) = line_bounds(data, scan_np);
        if text[scan_np..le].starts_with("##") || text[scan_np..le].starts_with("$$") {
            break;
        }
        scan_pos = scan_np;
        scan_le = le;
        scan_np = np;
    }

    if is_string_array {
        if !is_known_string_array_key(param) {
            return Err(InstrumentError::InvalidBruker(format!(
                "unknown JCAMP string array key ##${param}= at byte {}",
                b.pos()
            )));
        }
        emit_private_key_header(b, data, param, val_start)?;
        emit_array_spec(b, data, pos)?;
        loop {
            parse_string_array_line(b, text, data, param, pos, line_end, next_pos)?;
            pos = next_pos;
            if pos >= data.len() {
                break;
            }
            let (le, np) = line_bounds(data, pos);
            if text[pos..le].starts_with("##") || text[pos..le].starts_with("$$") {
                break;
            }
            line_end = le;
            next_pos = np;
        }
        return Ok(());
    }

    emit_private_key_header(b, data, param, val_start)?;
    emit_array_spec(b, data, pos)?;
    loop {
        let seg = &text[pos..line_end];
        let mut all_bool = false;
        for tok in seg.split_ascii_whitespace() {
            if matches!(tok, "yes" | "no") {
                all_bool = true;
            } else if !is_number_token(tok) {
                return Err(InstrumentError::InvalidBruker(format!(
                    "non-numeric token '{tok}' in numeric array ##${param}= at byte {pos}"
                )));
            }
        }
        let trimmed_start = skip_hws(data, pos, line_end);
        let trimmed_end = rtrim_hws(data, trimmed_start, line_end);
        b.emit_whitespace(trimmed_start)?;
        if all_bool {
            let mut cur = trimmed_start;
            while cur < trimmed_end {
                let ws = skip_hws(data, cur, trimmed_end);
                b.emit_whitespace(ws)?;
                cur = ws;
                let tok_end = cur
                    + data[cur..trimmed_end]
                        .iter()
                        .take_while(|c| !c.is_ascii_whitespace())
                        .count();
                let tok = &text[cur..tok_end];
                if matches!(tok, "yes" | "no") {
                    b.emit_fixed(tok.as_bytes())?;
                } else {
                    b.emit_number(tok_end)?;
                }
                cur = tok_end;
            }
        } else {
            b.emit_numeric_array(trimmed_end)?;
        }
        b.emit_whitespace(next_pos)?;
        pos = next_pos;
        if pos >= data.len() {
            break;
        }
        let (le, np) = line_bounds(data, pos);
        if text[pos..le].starts_with("##") || text[pos..le].starts_with("$$") {
            break;
        }
        line_end = le;
        next_pos = np;
    }
    Ok(())
}

fn parse_string_array_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    param: &str,
    start: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    let mut cur = start;
    while cur < line_end {
        let ws_end = skip_hws(data, cur, line_end);
        b.emit_whitespace(ws_end)?;
        cur = ws_end;
        if cur >= line_end {
            break;
        }
        if data[cur] != b'<' {
            return Err(InstrumentError::InvalidBruker(format!(
                "expected '<' in string array ##${param}= at byte {cur}"
            )));
        }
        let Some(gt_rel) = text[cur + 1..line_end].find('>') else {
            return Err(InstrumentError::InvalidBruker(format!(
                "unterminated '<' in string array ##${param}= at byte {cur}"
            )));
        };
        let inner_start = cur + 1;
        let inner_end = inner_start + gt_rel;
        b.emit_fixed(b"<")?;
        if inner_start < inner_end {
            let item = &text[inner_start..inner_end];
            let role = classify_string_array_item(param, item).ok_or_else(|| {
                InstrumentError::InvalidBruker(format!(
                    "disallowed string array item in ##${param}= at byte {inner_start}"
                ))
            })?;
            b.emit_string(inner_end, role)?;
        }
        b.emit_fixed(b">")?;
        cur = inner_end + 1;
    }
    b.emit_whitespace(next_pos)
}

fn parse_xy_block(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    key: &str,
    val_start: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    let spec_end = rtrim_hws(data, val_start, line_end);
    let spec = &text[val_start..spec_end];
    if !matches!(spec, "(XY..XY)" | "(X++(Y..Y))") {
        return Err(InstrumentError::InvalidBruker(format!(
            "unsupported XYPOINTS/XYDATA spec '{spec}' at byte {val_start}"
        )));
    }
    emit_jcamp_key_header(b, data, key, val_start)?;
    b.emit_fixed(spec.as_bytes())?;
    b.emit_whitespace(next_pos)?;
    let mut pos = next_pos;
    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        if line.starts_with("##") || line.starts_with("$$") {
            break;
        }
        let trimmed_start = skip_hws(data, pos, le);
        let trimmed_end = rtrim_hws(data, trimmed_start, le);
        if trimmed_start < trimmed_end {
            for tok in text[trimmed_start..trimmed_end]
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
            {
                if tok.is_empty() {
                    continue;
                }
                if !is_number_token(tok) {
                    return Err(InstrumentError::InvalidBruker(format!(
                        "non-numeric XY data token at byte {pos}"
                    )));
                }
            }
            b.emit_whitespace(trimmed_start)?;
            b.emit_numeric_array(trimmed_end)?;
        }
        b.emit_whitespace(np)?;
        pos = np;
    }
    Ok(())
}

fn parse_audit_trail_header_and_entries(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    val_ws_end: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    emit_jcamp_key_header(b, data, "AUDIT TRAIL", val_ws_end)?;
    let rest_end = rtrim_hws(data, val_ws_end, line_end);
    if val_ws_end < rest_end {
        b.emit_fixed(b"$$")?;
        let cmt_start = skip_hws(data, b.pos(), rest_end);
        b.emit_whitespace(cmt_start)?;
        b.emit_fixed(b"(NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)")?;
    }
    b.emit_whitespace(next_pos)?;
    parse_audit_entries(b, text, data, next_pos)
}

fn parse_audit_entries(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    mut pos: usize,
) -> Result<()> {
    while pos < data.len() {
        let (le, np) = line_bounds(data, pos);
        let line = &text[pos..le];
        if line.starts_with("##") {
            break;
        }
        if line.is_empty() || line.bytes().all(|c| c == b' ' || c == b'\t') {
            b.emit_whitespace(np)?;
            pos = np;
            continue;
        }
        if line.starts_with("$$") {
            parse_dollar_comment(b, text, pos, le, np)?;
            pos = np;
            continue;
        }
        if line.starts_with('(') {
            pos = parse_one_audit_tuple(b, text, data, pos)?;
            continue;
        }
        if parse_plain_audit_line(b, text, pos, le, np)? {
            pos = np;
            continue;
        }
        return Err(InstrumentError::InvalidBruker(format!(
            "unexpected audit trail line at byte {pos}"
        )));
    }
    Ok(())
}

fn parse_plain_audit_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    pos: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<bool> {
    let line = &text[pos..line_end];
    if let Some(ts_len) = timestamp_prefix_len(line)
        && line[ts_len..].contains("by user '")
    {
        b.emit_string(pos + ts_len, StringRole::Timestamp)?;
        parse_audit_what_line(b, text, pos + ts_len, line_end)?;
        b.emit_whitespace(next_pos)?;
        return Ok(true);
    }
    Ok(false)
}

fn parse_one_audit_tuple(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    start: usize,
) -> Result<usize> {
    b.emit_fixed(b"(")?;
    let mut cur = skip_hws(data, start + 1, data.len());
    b.emit_whitespace(cur)?;

    let num_start = cur;
    while cur < data.len() && data[cur].is_ascii_digit() {
        cur += 1;
    }
    if cur == num_start {
        return Err(InstrumentError::InvalidBruker(format!(
            "missing audit entry number at byte {start}"
        )));
    }
    b.emit_number(cur)?;

    let roles = [
        StringRole::Timestamp,
        StringRole::AuditWho,
        StringRole::AuditHost,
        StringRole::AuditProcess,
        StringRole::AuditProcess,
    ];
    for (idx, role) in roles.into_iter().enumerate() {
        cur = expect_comma_open_angle(b, data, cur)?;
        let close = find_angle_close_single_line(data, cur).ok_or_else(|| {
            InstrumentError::InvalidBruker(format!("unterminated audit tuple field at byte {cur}"))
        })?;
        let val = &text[cur..close];
        match idx {
            0 if !val.is_empty() && timestamp_prefix_len(val) != Some(val.len()) => {
                return Err(InstrumentError::InvalidBruker(format!(
                    "invalid audit timestamp '{val}' at byte {cur}"
                )));
            }
            3 if !val.is_empty() && !is_valid_audit_process(val) => {
                return Err(InstrumentError::InvalidBruker(format!(
                    "invalid audit process '{val}' at byte {cur}"
                )));
            }
            4 if !val.is_empty() && !is_valid_topspin_version(val) => {
                return Err(InstrumentError::InvalidBruker(format!(
                    "invalid audit version '{val}' at byte {cur}"
                )));
            }
            _ => {}
        }
        b.emit_string(close, role)?;
        b.emit_fixed(b">")?;
        cur = close + 1;
    }

    cur = skip_ws_and_newlines(data, cur);
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b',') {
        return Err(InstrumentError::InvalidBruker(format!(
            "expected ',' before audit WHAT field at byte {cur}"
        )));
    }
    b.emit_fixed(b",")?;
    cur += 1;
    cur = skip_ws_and_newlines(data, cur);
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b'<') {
        return Err(InstrumentError::InvalidBruker(format!(
            "expected '<' opening audit WHAT field at byte {cur}"
        )));
    }
    b.emit_fixed(b"<")?;
    cur += 1;

    let close_gt = find_audit_what_close(data, cur).ok_or_else(|| {
        InstrumentError::InvalidBruker(format!("unterminated audit WHAT field at byte {cur}"))
    })?;

    parse_audit_what_body(b, text, data, cur, close_gt)?;

    b.emit_fixed(b">)")?;
    let after_tuple = close_gt + 2;
    let (_, next_pos) = line_bounds(data, after_tuple);
    b.emit_whitespace(next_pos)?;
    Ok(next_pos)
}

fn find_audit_what_close(data: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i + 1 < data.len() {
        if data[i] == b'>' && data[i + 1] == b')' {
            let after = i + 2;
            if after == data.len()
                || data[after] == b'\n'
                || data[after] == b'\r'
                || data[after] == b' '
                || data[after] == b'\t'
            {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_audit_what_body(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    start: usize,
    end: usize,
) -> Result<()> {
    let mut pos = start;
    let mut in_title_comment = false;
    while pos < end {
        let rel_nl = data[pos..end]
            .iter()
            .position(|&c| c == b'\n' || c == b'\r');
        let line_end = rel_nl.map_or(end, |r| pos + r);
        in_title_comment =
            parse_audit_what_line_stateful(b, text, pos, line_end, in_title_comment)?;
        let next = if line_end < end {
            if data[line_end] == b'\r' && line_end + 1 < end && data[line_end + 1] == b'\n' {
                line_end + 2
            } else {
                line_end + 1
            }
        } else {
            end
        };
        b.emit_whitespace(next)?;
        pos = next;
    }
    Ok(())
}

fn parse_audit_what_line_stateful(
    b: &mut SpanBuilder<'_>,
    text: &str,
    start: usize,
    end: usize,
    in_title_comment: bool,
) -> Result<bool> {
    let lead_end = skip_hws(text.as_bytes(), start, end);
    let trimmed_end = rtrim_hws(text.as_bytes(), lead_end, end);
    let line = &text[lead_end..trimmed_end];
    if in_title_comment {
        b.emit_whitespace(lead_end)?;
        if let Some(end_rel) = line.find("TITLE_END") {
            b.emit_string(lead_end + end_rel, StringRole::SampleTitle)?;
            b.emit_fixed(b"TITLE_END")?;
            b.emit_whitespace(end)?;
            return Ok(false);
        }
        b.emit_string(trimmed_end, StringRole::SampleTitle)?;
        b.emit_whitespace(end)?;
        return Ok(true);
    }
    if let Some(after_title) = line.strip_prefix("TITLE=") {
        let body_start = lead_end + "TITLE=".len();
        b.emit_whitespace(lead_end)?;
        b.emit_fixed(b"TITLE=")?;
        if let Some(end_rel) = after_title.find("TITLE_END") {
            b.emit_string(body_start + end_rel, StringRole::SampleTitle)?;
            b.emit_fixed(b"TITLE_END")?;
            b.emit_whitespace(end)?;
            return Ok(false);
        }
        b.emit_string(trimmed_end, StringRole::SampleTitle)?;
        b.emit_whitespace(end)?;
        return Ok(true);
    }
    parse_audit_what_line(b, text, start, end)?;
    Ok(false)
}

fn parse_audit_what_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    start: usize,
    end: usize,
) -> Result<()> {
    let lead_end = skip_hws(text.as_bytes(), start, end);
    let trimmed_end = rtrim_hws(text.as_bytes(), lead_end, end);
    b.emit_whitespace(lead_end)?;
    if lead_end == trimmed_end {
        return b.emit_whitespace(end);
    }
    let line = &text[lead_end..trimmed_end];

    if let Some(after) = line.strip_prefix("ICON-NMR User ID: ") {
        b.emit_fixed(b"ICON-NMR User ID: ")?;
        if !after.is_empty() {
            b.emit_string(trimmed_end, StringRole::User)?;
        }
        return b.emit_whitespace(end);
    }

    if let Some(uuid_str) = line.strip_prefix("on data set with UUID ") {
        b.emit_fixed(b"on data set with UUID ")?;
        if !uuid_str.is_empty() {
            b.emit_string(trimmed_end, StringRole::LabIdentifier)?;
        }
        return b.emit_whitespace(end);
    }

    if let Some(parsed) = match_quoted_dataset_and_path(line) {
        if let Some(prefix) = parsed.prefix {
            b.emit_fixed(prefix.as_bytes())?;
        }
        b.emit_whitespace(lead_end + parsed.d1_start)?;
        b.emit_number(lead_end + parsed.d1_end)?;
        if let Some((d2_s, d2_e)) = parsed.d2 {
            b.emit_whitespace(lead_end + d2_s)?;
            b.emit_number(lead_end + d2_e)?;
        }
        b.emit_whitespace(lead_end + parsed.q1_start - 1)?;
        b.emit_fixed(b"\"")?;
        b.emit_string(lead_end + parsed.q1_end, StringRole::DatasetName)?;
        b.emit_fixed(b"\"")?;
        b.emit_whitespace(lead_end + parsed.q2_start - 1)?;
        b.emit_fixed(b"\"")?;
        b.emit_string(lead_end + parsed.q2_end, StringRole::Path)?;
        b.emit_fixed(b"\"")?;
        return b.emit_whitespace(end);
    }

    if let Some((name_end, d1_start, d1_end, d2_start, d2_end, path_start)) =
        match_unquoted_dataset_and_path(line)
    {
        b.emit_string(lead_end + name_end, StringRole::DatasetName)?;
        b.emit_whitespace(lead_end + d1_start)?;
        b.emit_number(lead_end + d1_end)?;
        b.emit_whitespace(lead_end + d2_start)?;
        b.emit_number(lead_end + d2_end)?;
        b.emit_whitespace(lead_end + path_start)?;
        b.emit_string(trimmed_end, StringRole::Path)?;
        return b.emit_whitespace(end);
    }

    if line.contains("by user '") {
        return parse_by_user_line(b, text, lead_end, trimmed_end, end);
    }

    if let Some(path_rel) = find_embedded_path_offset(line) {
        if path_rel > 0 {
            let prefix = &line[..path_rel];
            if is_exact_audit_path_prefix(prefix) {
                let p_trim = prefix.trim_ascii();
                if !p_trim.is_empty() {
                    b.emit_fixed(p_trim.as_bytes())?;
                }
                b.emit_whitespace(lead_end + path_rel)?;
            } else {
                b.emit_string(lead_end + path_rel, StringRole::SampleTitle)?;
            }
        }
        let path_end = find_embedded_path_end(line, path_rel);
        b.emit_string(lead_end + path_end, StringRole::Path)?;
        if path_end < line.len() {
            let suffix = &line[path_end..];
            if matches!(suffix, "\"" | "'" | ")" | "\")" | "')") {
                b.emit_fixed(suffix.as_bytes())?;
            } else {
                b.emit_string(trimmed_end, StringRole::SampleTitle)?;
            }
        }
        return b.emit_whitespace(end);
    }

    if line.starts_with("changed parameter ") {
        return parse_audit_changed_param(b, text, lead_end, trimmed_end, end);
    }

    if is_masked_placeholder(line) {
        b.emit_string(trimmed_end, StringRole::SampleTitle)?;
        return b.emit_whitespace(end);
    }

    if is_md5_spaced_hex(line)
        || line
            .split_ascii_whitespace()
            .all(|tok| is_number_token(tok.trim_end_matches(',')))
    {
        b.emit_numeric_array(trimmed_end)?;
        return b.emit_whitespace(end);
    }

    if !is_exact_audit_what_line(line) {
        return Err(InstrumentError::InvalidBruker(format!(
            "unrecognized audit WHAT line at byte {lead_end}"
        )));
    }

    b.emit_string(trimmed_end, StringRole::AuditProcess)?;
    b.emit_whitespace(end)
}

fn parse_audit_changed_param(
    b: &mut SpanBuilder<'_>,
    text: &str,
    start: usize,
    trimmed_end: usize,
    line_end: usize,
) -> Result<()> {
    let line = &text[start..trimmed_end];
    let Some(to_rel) = line.rfind(" to ") else {
        return Err(InstrumentError::InvalidBruker(format!(
            "malformed audit changed parameter line at byte {start}"
        )));
    };
    let head = &line["changed parameter ".len()..to_rel];
    let head_toks: Vec<&str> = head.split_ascii_whitespace().collect();
    let valid_head = match head_toks.as_slice() {
        [dim, key] => is_audit_dim(dim) && is_audit_param_name(key),
        [dim, key, idx] => {
            is_audit_dim(dim)
                && is_audit_param_name(key)
                && !idx.is_empty()
                && idx.bytes().all(|c| c.is_ascii_digit())
        }
        _ => false,
    };
    if !valid_head {
        return Err(InstrumentError::InvalidBruker(format!(
            "unknown audit changed parameter target at byte {start}"
        )));
    }
    let val_start = start + to_rel + " to ".len();
    let val = &text[val_start..trimmed_end];
    b.emit_fixed(b"changed parameter ")?;
    let bytes = text.as_bytes();
    for (i, tok) in head_toks.iter().enumerate() {
        let ws_end = skip_hws(bytes, b.pos(), start + to_rel);
        b.emit_whitespace(ws_end)?;
        if i == 2 {
            b.emit_number(b.pos() + tok.len())?;
        } else {
            b.emit_fixed(tok.as_bytes())?;
        }
    }
    b.emit_whitespace(start + to_rel)?;
    b.emit_fixed(b" to ")?;
    if is_number_token(val)
        || in_closed_set(VENDOR_NUCLEI, val)
        || in_closed_set(VENDOR_PULPROGS, val)
        || in_closed_set(VENDOR_AUNM, val)
        || in_closed_set(VENDOR_CPDPRG, val)
        || matches!(
            val,
            "QF" | "QF(no-frequency)"
                | "States-TPPI"
                | "TPPI"
                | "Echo-Antiecho"
                | "States"
                | "non-uniform_sampling"
                | "pk"
                | "ps"
                | "mc"
                | "no"
                | "yes"
                | "SMSQ10.100"
                | "SINE.100"
                | "Difftrap"
                | "HMBC"
                | "HSQC"
                | "COSY"
                | "NOESY"
                | "PROTON"
                | "C13"
                | "DEPT135"
                | "DOSY"
        )
    {
        b.emit_string(trimmed_end, StringRole::AuditProcess)?;
    } else {
        b.emit_string(trimmed_end, StringRole::LabIdentifier)?;
    }
    b.emit_whitespace(line_end)
}

fn is_audit_dim(dim: &str) -> bool {
    matches!(dim, "F1" | "F2" | "F3" | "1" | "2" | "3")
}

fn is_audit_param_name(key: &str) -> bool {
    constants::is_known_jcamp_key(key)
        || matches!(
            key,
            "AQ" | "AUNM"
                | "BF1"
                | "BF2"
                | "CNST1"
                | "CNST2"
                | "CNST4"
                | "CNST12"
                | "CPDPRG1"
                | "CPDPRG2"
                | "CPDPRG3"
                | "D"
                | "D1"
                | "D8"
                | "D16"
                | "D20"
                | "D21"
                | "DE"
                | "DS"
                | "DW"
                | "FnMODE"
                | "FnTYPE"
                | "GPNAM"
                | "GPZ"
                | "GPZ1"
                | "GPZ2"
                | "LB"
                | "MC2"
                | "NLOGCH"
                | "NS"
                | "NUC1"
                | "NUC2"
                | "NusAMOUNT"
                | "O1"
                | "O1P"
                | "O2"
                | "O2P"
                | "P"
                | "P1"
                | "P2"
                | "P16"
                | "P19"
                | "P30"
                | "PH_mod"
                | "PLW1"
                | "PLW2"
                | "PULPROG"
                | "RG"
                | "SI"
                | "SPECTYP"
                | "SW"
                | "TD"
                | "VCLIST"
                | "VDLIST"
        )
        || key
            .strip_prefix(['D', 'P'])
            .is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit()))
        || key
            .strip_prefix("CNST")
            .or_else(|| key.strip_prefix("GPZ"))
            .or_else(|| key.strip_prefix("PLW"))
            .or_else(|| key.strip_prefix("CPDPRG"))
            .is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit()))
}

fn parse_by_user_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    start: usize,
    trimmed_end: usize,
    line_end: usize,
) -> Result<()> {
    let line = &text[start..trimmed_end];
    let Some(by_idx) = line.find("by user '") else {
        return Err(InstrumentError::InvalidBruker(format!(
            "malformed by-user audit line at byte {start}"
        )));
    };
    let prefix = &line[..by_idx];
    if let Some((verb, instr_end, host_start, host_end)) = match_exact_by_user_prefix(prefix) {
        b.emit_fixed(verb.as_bytes())?;
        let instr = &prefix[verb.len()..instr_end];
        let instr_role = if matches!(instr, "Avance NEO 400" | "Avance NEO 600" | "spect") {
            StringRole::AuditProcess
        } else {
            StringRole::LabIdentifier
        };
        b.emit_string(start + instr_end, instr_role)?;
        b.emit_fixed(b"' (")?;
        let _ = host_start;
        b.emit_string(start + host_end, StringRole::AuditHost)?;
        b.emit_fixed(b") ")?;
    } else if prefix.trim_ascii().is_empty() {
        b.emit_whitespace(start + by_idx)?;
    } else if prefix.trim_ascii() == "acquisition" {
        let p_ws = skip_hws(text.as_bytes(), start, start + by_idx);
        b.emit_whitespace(p_ws)?;
        b.emit_fixed(b"acquisition")?;
        b.emit_whitespace(start + by_idx)?;
    } else {
        b.emit_string(start + by_idx, StringRole::SampleTitle)?;
    }

    b.emit_fixed(b"by user '")?;
    let user_start = by_idx + "by user '".len();
    let cur = if let Some(close_q) = line[user_start..].find('\'') {
        let user_end = user_start + close_q;
        b.emit_string(start + user_end, StringRole::AuditWho)?;
        b.emit_fixed(b"'")?;
        user_end + 1
    } else {
        b.emit_string(trimmed_end, StringRole::AuditWho)?;
        return b.emit_whitespace(line_end);
    };

    let rest = &line[cur..];
    if rest.is_empty() {
        return b.emit_whitespace(line_end);
    }
    if matches!(rest.trim_ascii(), "started" | "completed" | "aborted") {
        let r_ws = skip_hws(text.as_bytes(), start + cur, trimmed_end);
        b.emit_whitespace(r_ws)?;
        b.emit_fixed(rest.trim_ascii().as_bytes())?;
        return b.emit_whitespace(line_end);
    }
    if let Some(after_host) = rest.strip_prefix(" on host '")
        && let Some(close_q) = after_host.find('\'')
    {
        let host_start = cur + " on host '".len();
        let host_end = host_start + close_q;
        b.emit_fixed(b" on host '")?;
        b.emit_string(start + host_end, StringRole::AuditHost)?;
        b.emit_fixed(b"'")?;
        if host_end + 1 < line.len() {
            b.emit_string(trimmed_end, StringRole::SampleTitle)?;
        }
        return b.emit_whitespace(line_end);
    }

    b.emit_string(trimmed_end, StringRole::SampleTitle)?;
    b.emit_whitespace(line_end)
}

fn match_exact_by_user_prefix(prefix: &str) -> Option<(&'static str, usize, usize, usize)> {
    let verb = if prefix.starts_with("created by zg on '") {
        "created by zg on '"
    } else if prefix.starts_with("continued by go on '") {
        "continued by go on '"
    } else {
        return None;
    };
    let verb_len = verb.len();
    let after_verb = &prefix[verb_len..];
    let close_instr = after_verb.find("' (")?;
    let instr_end = verb_len + close_instr;
    let host_start = instr_end + "' (".len();
    let after_host_open = &prefix[host_start..];
    let close_paren = after_host_open.find(") ")?;
    let host_end = host_start + close_paren;
    if host_end + 2 == prefix.len() {
        Some((verb, instr_end, host_start, host_end))
    } else {
        None
    }
}

fn is_exact_audit_path_prefix(prefix: &str) -> bool {
    let t = prefix.trim_ascii();
    t.is_empty()
        || matches!(
            t,
            "rpar" | "wpar" | "read" | "from" | "wrpa from" | "wrp from" | "wra from" | "rvpp from"
        )
}

struct QuotedDatasetAndPath {
    prefix: Option<&'static str>,
    d1_start: usize,
    d1_end: usize,
    d2: Option<(usize, usize)>,
    q1_start: usize,
    q1_end: usize,
    q2_start: usize,
    q2_end: usize,
}

fn match_quoted_dataset_and_path(line: &str) -> Option<QuotedDatasetAndPath> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut matched_prefix = None;
    for prefix in [
        "wrpa from ",
        "wrp from ",
        "wra from ",
        "rvpp from ",
        "sub2 ",
        "add2 ",
    ] {
        if line.starts_with(prefix) {
            i = prefix.len();
            matched_prefix = Some(prefix);
            break;
        }
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let d1_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d1_end = i;
    if d1_end == d1_start || i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
        return None;
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut d2 = None;
    if bytes.get(i).is_some_and(u8::is_ascii_digit) {
        let d2_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let d2_end = i;
        if i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
            return None;
        }
        d2 = Some((d2_start, d2_end));
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let q1_start = i + 1;
    let q1_close = line[q1_start..].find('"')? + q1_start;
    let mut j = q1_close + 1;
    if j >= bytes.len() || !bytes[j].is_ascii_whitespace() {
        return None;
    }
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    let q2_start = j + 1;
    let q2_close = line[q2_start..].find('"')? + q2_start;
    if q2_close + 1 != line.len() {
        return None;
    }
    let q2 = &line[q2_start..q2_close];
    if is_filesystem_path(q2) || is_masked_placeholder(q2) {
        Some(QuotedDatasetAndPath {
            prefix: matched_prefix,
            d1_start,
            d1_end,
            d2,
            q1_start,
            q1_end: q1_close,
            q2_start,
            q2_end: q2_close,
        })
    } else {
        None
    }
}

fn match_unquoted_dataset_and_path(
    line: &str,
) -> Option<(usize, usize, usize, usize, usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'"' {
        i += 1;
    }
    if i == 0 || i >= bytes.len() {
        return None;
    }
    let name_end = i;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let d1_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d1_end = i;
    if d1_end == d1_start || i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
        return None;
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let d2_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d2_end = i;
    if d2_end == d2_start || i >= bytes.len() || !bytes[i].is_ascii_whitespace() {
        return None;
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let path_start = i;
    let rest = &line[path_start..];
    if (is_filesystem_path(rest) && rest.contains(['/', '\\'])) || is_masked_placeholder(rest) {
        Some((name_end, d1_start, d1_end, d2_start, d2_end, path_start))
    } else {
        None
    }
}

fn find_embedded_path_offset(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if i + 3 <= bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'/' | b'\\')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            return Some(i);
        }
    }
    None
}

fn find_embedded_path_end(line: &str, start: usize) -> usize {
    let rest = &line[start..];
    rest.find(['"', '\'', '>', ')'])
        .map_or(line.len(), |r| start + r)
}

fn expect_comma_open_angle(b: &mut SpanBuilder<'_>, data: &[u8], mut cur: usize) -> Result<usize> {
    cur = skip_hws(data, cur, data.len());
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b',') {
        return Err(InstrumentError::InvalidBruker(format!(
            "expected ',' in audit tuple at byte {cur}"
        )));
    }
    b.emit_fixed(b",")?;
    cur += 1;
    cur = skip_hws(data, cur, data.len());
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b'<') {
        return Err(InstrumentError::InvalidBruker(format!(
            "expected '<' in audit tuple at byte {cur}"
        )));
    }
    b.emit_fixed(b"<")?;
    cur += 1;
    Ok(cur)
}

fn find_angle_close_single_line(data: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i < data.len() {
        if data[i] == b'>' {
            return Some(i);
        }
        if data[i] == b'\n' || data[i] == b'\r' {
            return None;
        }
        i += 1;
    }
    None
}

fn classify_private_string_key(param: &str, val: &str) -> Option<StringRole> {
    if is_numbered_prefix(param, "USER")
        || is_numbered_prefix(param, "USERA")
        || is_numbered_prefix(param, "USERP")
    {
        return Some(StringRole::User);
    }
    if is_numbered_prefix(param, "DATPATH")
        || is_numbered_prefix(param, "DU")
        || is_numbered_prefix(param, "MULTDISP")
    {
        return Some(StringRole::Path);
    }
    if is_numbered_prefix(param, "NAME") {
        return Some(StringRole::DatasetName);
    }
    if matches!(
        param,
        "TI" | "SAMPLEID"
            | "COMPOUND"
            | "MOL"
            | "NMR"
            | "RACK_ID"
            | "IMPURITIES"
            | "CUSTOM_IMPURITIES"
            | "SHAPE_USER_DEF"
            | "DETAILS"
            | "CHEMSTR"
    ) {
        return Some(StringRole::SampleTitle);
    }
    if is_always_masked_lab_id_key(param) {
        return Some(StringRole::LabIdentifier);
    }
    match param {
        "INSTRUM" => Some(
            if matches!(val, "Avance NEO 400" | "Avance NEO 600" | "spect") {
                StringRole::VendorParam
            } else {
                StringRole::LabIdentifier
            },
        ),
        "SOLVENT" => Some(if in_closed_set(VENDOR_SOLVENTS, val) {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "PULPROG" => Some(if in_closed_set(VENDOR_PULPROGS, val) {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "AUNM" => Some(if in_closed_set(VENDOR_AUNM, val) {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "AUNMP" => Some(if in_closed_set(VENDOR_AUNMP, val) {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "LAYOUT" => Some(if in_closed_set(VENDOR_LAYOUTS, val) {
            StringRole::VendorParam
        } else {
            StringRole::Path
        }),
        "VCLIST" => Some(if val == "CCCCCCCCCCCCCCC" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "VDLIST" => Some(if val == "DDDDDDDDDDDDDDD" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "VALIST" => Some(if val == "valist" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "VPLIST" => Some(if val == "PPPPPPPPPPPPPPP" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "VTLIST" => Some(if val == "TTTTTTTTTTTTTTT" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "NUSLIST" => Some(if val == "automatic" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "PYNM" => Some(if val == "acqu.py" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "PYNMP" => Some(if val == "proc.py" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "SREGLST" => Some(if in_closed_set(VENDOR_SREGLST, val) {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "SUPPFREQ_FILE" => Some(if val == "solvents.f1list" {
            StringRole::VendorParam
        } else if is_filesystem_path(val) {
            StringRole::Path
        } else {
            StringRole::LabIdentifier
        }),
        "MASRLST" => Some(if val == "masrlst" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "Xlist" => Some(if val == "difflist" {
            StringRole::VendorParam
        } else {
            StringRole::LabIdentifier
        }),
        "ZGOPTNS" => Some(
            if matches!(val, "-DCALC_SPOFFS" | "-DDCP" | "-DEDIT" | "-DFLAG_BLK") {
                StringRole::VendorParam
            } else {
                StringRole::LabIdentifier
            },
        ),
        "NUC1" | "NUC2" | "NUC3" | "NUC4" | "NUC5" | "NUC6" | "NUC7" | "NUC8" | "LOCNUC"
        | "DECBNUC" | "DECNUC" | "NUCLEUS" | "AXNUC" => {
            in_closed_set(VENDOR_NUCLEI, val).then_some(StringRole::VendorParam)
        }
        "AXNAME" => matches!(val, "F1" | "F2" | "F3").then_some(StringRole::VendorParam),
        "AXUNIT" => {
            matches!(val, "log(m2/s)" | "s" | "ppm" | "Hz").then_some(StringRole::VendorParam)
        }
        "DFORMAT" => (val == "normdp").then_some(StringRole::VendorParam),
        "LFORMAT" => (val == "normlp").then_some(StringRole::VendorParam),
        "PFORMAT" => (val == "normpl").then_some(StringRole::VendorParam),
        "TYPE" => (val == "nmr").then_some(StringRole::VendorParam),
        "SPECTYP" => matches!(
            val,
            "C13"
                | "COSY"
                | "DEPT135"
                | "DEPT45"
                | "DEPT90"
                | "DOSY"
                | "HMBC"
                | "HSQC"
                | "HSQC_TOCSY"
                | "NOESY"
                | "PROTON"
                | "ROESY"
                | "SCREEN_T2"
                | "TOCSY"
        )
        .then_some(StringRole::VendorParam),
        "SOLVOLD" => (val == "off").then_some(StringRole::VendorParam),
        "LOCKCONF" => (val == "DLM").then_some(StringRole::VendorParam),
        "SLCBCONF" => (val == "SHNV").then_some(StringRole::VendorParam),
        "SUPPFREQ_SOURCE" => {
            matches!(val, "O1P" | "SOLVENT_FILE").then_some(StringRole::VendorParam)
        }
        "LISTTYP" => {
            matches!(val, "difflist" | "vclist" | "vdlist").then_some(StringRole::VendorParam)
        }
        "PDTYP" => matches!(val, "pd" | "<pd").then_some(StringRole::VendorParam),
        "INREG" | "OUTREG" | "REMREG" => {
            is_numeric_or_ratio(val).then_some(StringRole::VendorParam)
        }
        "ACBTY" | "BACSTY" | "BARPTY" | "BMPCTY" | "BPSUTY" | "BSMSTY" | "CPDBTY" | "CRCOTY"
        | "FGSVTY" | "FRONTTY" | "GPSCUTY" | "GTUTY" | "HPCUTY" | "INJPTY" | "LOCKTY" | "MASTY"
        | "PHF4TY" | "PREPTY" | "RFSVTY" | "ROBOTTY" | "RX22TY" | "RXMSTY" | "SCMTY" | "TOSITY"
        | "VTUTY" => (val == "no").then_some(StringRole::VendorParam),
        "TopSpinVersion" => val
            .strip_prefix("TopSpin ")
            .is_some_and(is_valid_version_tail)
            .then_some(StringRole::VendorParam),
        "SpectrOsVersion" => (!val.is_empty()
            && val.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .then_some(StringRole::VendorParam),
        "SHAPE_EXMODE" => matches!(
            val,
            "Adiabatic"
                | "CompositeAdiabatic"
                | "Excitation"
                | "Gradient"
                | "Universal"
                | "Inversion"
                | "Refocusing"
                | "Decoupling"
                | "None"
        )
        .then_some(StringRole::VendorParam),
        "SHAPE_MAN" => (val == "M").then_some(StringRole::VendorParam),
        "SHAPE_OFFS" => (!val.is_empty() && val.split_ascii_whitespace().all(is_number_token))
            .then_some(StringRole::VendorParam),
        "SHAPE_TYPE" => matches!(
            val,
            "Excitation"
                | "Inversion"
                | "None"
                | "Refocussing"
                | "Refocusing"
                | "Decoupling"
                | "Other"
        )
        .then_some(StringRole::VendorParam),
        "SHAPE_PARAMETERS" => {
            in_closed_set(VENDOR_SHAPE_PARAMETERS, val).then_some(StringRole::VendorParam)
        }
        "FITFKT" => is_valid_fitfkt(val).then_some(StringRole::VendorParam),
        _ => None,
    }
}

fn is_always_masked_lab_id_key(param: &str) -> bool {
    matches!(
        param,
        "FQ1LIST"
            | "FQ2LIST"
            | "FQ3LIST"
            | "FQ4LIST"
            | "FQ5LIST"
            | "FQ6LIST"
            | "FQ7LIST"
            | "FQ8LIST"
            | "Location"
            | "CustRegisterNo"
            | "ServiceNo"
            | "CURPLOT"
            | "CUREXP"
            | "CURPRIN"
            | "AUTOPOS"
            | "OrderNo"
            | "UUID"
            | "DateTimeCreated"
            | "EXP"
            | "Description"
            | "ProbeDescription"
            | "PROBHD"
            | "EpuMacAddress"
            | "ConsolePnSn"
            | "CryoProAccPnSn"
            | "MagnCoilPnSn"
            | "MagnDewarPnSn"
            | "ShimSysMatId"
            | "ShimSysAngle"
            | "ShimSysOffset"
            | "GRDPROG"
            | "DFILT"
            | "PHLIST"
            | "BACSOPT"
            | "FUNCMOD"
            | "TUBE_TYPE"
            | "PANEL_COL"
            | "PANEL_ROW"
            | "SHAPE_EXPAND"
            | "SHAPE_PARAMETER"
            | "TCubeSeqDevice"
            | "AQSETH1"
            | "AQSETH2"
            | "AppEth"
            | "AppPort"
            | "BSMSETH"
            | "BmpcEth"
            | "BmpcFw"
            | "BmpcPn"
            | "BmpcPort"
            | "BmpcSn"
            | "BmuEth"
            | "BmuFw"
            | "BmuPn"
            | "BmuSn"
            | "BnlEth"
            | "BnlFw"
            | "BnlPn"
            | "BnlSn"
            | "BsmsAuxEth"
            | "CmrEth"
            | "CmrPartNo"
            | "CmrPort"
            | "CmrSerNo"
            | "CryoCoolUnitEth"
            | "CryoCoolUnitFw"
            | "CryoCoolUnitPn"
            | "CryoCoolUnitSn"
            | "Ctb1Eth"
            | "DRMSETH"
            | "FourPeriBdEth"
            | "FourShimBdEth"
            | "GCubeEth"
            | "Gctu2Eth"
            | "GcubeSaCtrEth"
            | "IPSOETH"
            | "LDUETH"
            | "LtMasEth"
            | "MasEth"
            | "MwscuEth"
            | "MwscuPort"
            | "PerMagEth"
            | "ProdigyEth"
            | "ProdigyFw"
            | "ProdigyPn"
            | "ProdigySn"
            | "RheoNmrEth"
            | "RockSwitchEth"
            | "TCubeEth"
            | "VTUETH"
    )
}

fn is_numeric_or_ratio(val: &str) -> bool {
    if let Some((a, b)) = val.split_once('/') {
        is_number_token(a) && is_number_token(b)
    } else {
        is_number_token(val)
    }
}

fn is_valid_fitfkt(val: &str) -> bool {
    let (args, expected) = if let Some(rest) = val.strip_prefix("t1/t2(") {
        (rest.strip_suffix(')'), 3usize)
    } else if let Some(rest) = val.strip_prefix("vargrad(") {
        (rest.strip_suffix(')'), 5usize)
    } else {
        return false;
    };
    let Some(args) = args else {
        return false;
    };
    let parts: Vec<&str> = args.split(',').map(str::trim_ascii).collect();
    parts.len() == expected && parts.iter().all(|p| is_number_token(p))
}

fn is_numbered_prefix(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.bytes().all(|b| b.is_ascii_digit()))
}

fn is_known_string_array_key(param: &str) -> bool {
    is_numbered_prefix(param, "PramPPowNucW")
        || is_masked_string_array_key(param)
        || matches!(
            param,
            "BlaNam"
                | "BsmsLockNuclei"
                | "CPDPRG"
                | "DrxFiltGrpDel"
                | "FCubeDrxDevice"
                | "FCubeRtdDevice"
                | "GCubeProcDevice"
                | "GCubeRtdDevice"
                | "GPNAM"
                | "GradAmpName"
                | "NAMPD"
                | "NUCOFFS"
                | "PRAMP"
                | "PROBINPUTS"
                | "SHL_EXMODE"
                | "SHL_FUNCTION"
                | "SHL_TYPE"
                | "SPNAM"
                | "SUBNAM"
                | "SamChgProtocol"
                | "TrxFreqFormula"
        )
}

fn is_masked_string_array_key(param: &str) -> bool {
    matches!(
        param,
        "BGAETH"
            | "BSAETH"
            | "BlaEth"
            | "BlaPN"
            | "BlaSN"
            | "BpduEth"
            | "CubeEth"
            | "DRUETH"
            | "FCubeEth"
            | "FCubeSeqDevice"
            | "FuncModFRange"
            | "FuncModPN"
            | "FuncModSN"
            | "GCubeSeqDevice"
            | "GradAmpPN"
            | "GradAmpSN"
            | "HDIETH"
            | "LDUETH"
            | "LVDSSPLITETH"
            | "PduEth"
            | "PreampModPN"
            | "PreampModSN"
            | "SHL_EXPAND"
            | "SHL_GCO"
            | "SHL_MAN"
            | "SHL_OFFS"
            | "SHL_SF"
            | "SamChgEth"
            | "SamChgPort"
            | "TrxPN"
            | "TrxSN"
            | "VCubeEth"
            | "VpuPN"
            | "VpuSN"
            | "WAVEMAKER"
    )
}

fn classify_string_array_item(param: &str, item: &str) -> Option<StringRole> {
    if is_masked_string_array_key(param) {
        return Some(StringRole::LabIdentifier);
    }
    if is_numbered_prefix(param, "PramPPowNucW") {
        let (nuc, num) = item.split_once('/')?;
        return (in_closed_set(VENDOR_NUCLEI, nuc) && is_number_token(num))
            .then_some(StringRole::VendorParam);
    }
    match param {
        "SPNAM" => Some(if in_closed_set(VENDOR_SHAPES, item) {
            StringRole::VendorParam
        } else {
            StringRole::DatasetName
        }),
        "GPNAM" => Some(if matches!(item, "Difftrap" | "SINE.100" | "SMSQ10.100") {
            StringRole::VendorParam
        } else {
            StringRole::DatasetName
        }),
        "CPDPRG" => Some(if in_closed_set(VENDOR_CPDPRG, item) {
            StringRole::VendorParam
        } else {
            StringRole::DatasetName
        }),
        "SUBNAM" => Some(if item.is_empty() || item == "\"\"" {
            StringRole::VendorParam
        } else {
            StringRole::DatasetName
        }),
        "BlaNam" => matches!(
            item,
            "AV4 BLABBH2H 500/100/150 200-600"
                | "AV4 BLABBH500/100 200-600"
                | "BLA2BB 150/60 20-400"
                | "BSMS/2 LOCK TRANSCEIVER 400"
                | "BSMS/2 LOCK TRANSCEIVER 600"
        )
        .then_some(StringRole::VendorParam),
        "BsmsLockNuclei" => matches!(item, "2H" | "no").then_some(StringRole::VendorParam),
        "DrxFiltGrpDel" => (!item.is_empty() && item.split(',').all(is_number_token))
            .then_some(StringRole::VendorParam),
        "FCubeDrxDevice" => is_bbu_device(item, "/dev/bbu/drx").then_some(StringRole::VendorParam),
        "FCubeRtdDevice" | "GCubeRtdDevice" => {
            (item == "no" || is_bbu_device(item, "/dev/bbu/rtd")).then_some(StringRole::VendorParam)
        }
        "GCubeProcDevice" => (item == "no" || is_bbu_device(item, "/dev/bbu/gproc"))
            .then_some(StringRole::VendorParam),
        "GradAmpName" => (item == "GAB in BSMS").then_some(StringRole::VendorParam),
        "NAMPD" => matches!(
            item,
            "1H/2H 1H" | "1H/2H 2H" | "2H" | "HPLNA 1H19F" | "XBB19F 2HP" | "XBB19F 2HS"
        )
        .then_some(StringRole::VendorParam),
        "NUCOFFS" => in_closed_set(VENDOR_NUCLEI, item).then_some(StringRole::VendorParam),
        "PRAMP" => (matches!(item, "00000000" | "no")
            || item
                .strip_prefix("tty")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())))
        .then_some(StringRole::VendorParam),
        "PROBINPUTS" => matches!(
            item,
            "19F/31P-199Hg/17O-109Ag" | "19F/31P-75As/139La-109Ag" | "1H" | "2H"
        )
        .then_some(StringRole::VendorParam),
        "SHL_EXMODE" => matches!(item, "Excitation" | "Gradient" | "Universal")
            .then_some(StringRole::VendorParam),
        "SHL_FUNCTION" => {
            matches!(item, "Ramp" | "Trapezoid" | "User").then_some(StringRole::VendorParam)
        }
        "SHL_TYPE" => matches!(item, "Excitation" | "None").then_some(StringRole::VendorParam),
        "SamChgProtocol" => (item == "CORBA").then_some(StringRole::VendorParam),
        "TrxFreqFormula" => is_valid_trx_freq_formula(item).then_some(StringRole::VendorParam),
        _ => None,
    }
}

fn is_bbu_device(item: &str, prefix: &str) -> bool {
    let Some(rest) = item.strip_prefix(prefix) else {
        return false;
    };
    let Some((a, b)) = rest.split_once('.') else {
        return false;
    };
    !a.is_empty()
        && !b.is_empty()
        && a.bytes().all(|c| c.is_ascii_digit())
        && b.bytes().all(|c| c.is_ascii_digit())
}

fn is_valid_trx_freq_formula(item: &str) -> bool {
    let Some(rest) = item.strip_prefix("TrxFreqFormula(") else {
        return false;
    };
    let Some(rest) = rest.strip_suffix("))") else {
        return false;
    };
    let Some((head, tail)) = rest.split_once(",'TRX',Trx(") else {
        return false;
    };
    let Some((n1, n2)) = head.split_once(',') else {
        return false;
    };
    if !is_number_token(n1) || !is_number_token(n2) {
        return false;
    }
    let parts: Vec<&str> = tail.split(',').collect();
    if parts.len() != 5 {
        return false;
    }
    let valid_trx_name = parts[1]
        .strip_prefix("'TRX ")
        .and_then(|s| s.strip_suffix('\''))
        .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
    is_number_token(parts[0])
        && valid_trx_name
        && is_number_token(parts[2])
        && is_number_token(parts[3])
        && is_number_token(parts[4])
}

fn is_known_inline_comment(cmt: &str) -> bool {
    if matches!(
        cmt,
        "modification sequence number"
            | "is the number of fits or point lists"
            | "End of List of Points"
    ) {
        return true;
    }
    if let Some(rest) = cmt.strip_prefix("End of List for Peak No. ") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn is_known_vendor_title(val: &str) -> bool {
    if val.starts_with("Parameter file, TopSpin ")
        || val.starts_with("Parameter file, TOPSPIN")
        || val.starts_with("Audit trail, TopSpin ")
        || val.starts_with("Audit trail, TOPSPIN")
    {
        let ver = val
            .split_once("TopSpin ")
            .or_else(|| val.split_once("TOPSPIN"))
            .map_or("", |(_, tail)| tail.trim_ascii());
        return is_valid_version_tail(ver);
    }
    matches!(val, "Parameter file" | "List of Points")
}

pub(crate) fn is_valid_version_tail(tail: &str) -> bool {
    let tail = tail.strip_prefix("Version").unwrap_or(tail).trim_ascii();
    !tail.is_empty()
        && tail
            .split_ascii_whitespace()
            .all(|tok| tok == "pl" || tok.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
}

fn is_known_shape_header(key: &str, val: &str) -> bool {
    if val.is_empty() {
        return true;
    }
    match key {
        "SHAPE_EXMODE" => matches!(
            val,
            "None"
                | "Excitation"
                | "Inversion"
                | "Refocusing"
                | "Decoupling"
                | "Adiabatic"
                | "CompositeAdiabatic"
                | "Gradient"
                | "Universal"
        ),
        "SHAPE_TYPE" => matches!(
            val,
            "Inversion"
                | "Excitation"
                | "Refocusing"
                | "Refocussing"
                | "Decoupling"
                | "Other"
                | "None"
        ),
        "SHAPE_PARAMETERS" => {
            in_closed_set(VENDOR_SHAPE_PARAMETERS, val)
                || val.bytes().all(|b| {
                    b.is_ascii_digit()
                        || matches!(
                            b,
                            b' ' | b',' | b'.' | b'-' | b'+' | b';' | b'=' | b'e' | b'E'
                        )
                })
        }
        _ => false,
    }
}

pub(crate) fn is_jcamp_date(val: &str) -> bool {
    let parts: Vec<&str> = if val.contains('/') {
        val.split('/').collect()
    } else {
        val.split('-').collect()
    };
    parts.len() == 3
        && (parts[0].len() == 2 || parts[0].len() == 4)
        && parts[1].len() == 2
        && parts[2].len() == 2
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
}

/// `HH:MM:SS` with an optional `.` and fraction of digits.
pub(crate) fn is_jcamp_time(val: &str) -> bool {
    let (base, fraction) = val.split_once('.').unwrap_or((val, "0"));
    let parts: Vec<&str> = base.split(':').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
        && !fraction.is_empty()
        && fraction.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_audit_process(val: &str) -> bool {
    in_closed_set(VENDOR_AUDIT_PROCESSES, val)
}

fn is_valid_topspin_version(val: &str) -> bool {
    val.strip_prefix("TopSpin ")
        .or_else(|| val.strip_prefix("TOPSPIN "))
        .or_else(|| val.strip_prefix("IconNMR "))
        .is_some_and(is_valid_version_tail)
}

fn is_exact_audit_what_line(line: &str) -> bool {
    if matches!(
        line,
        "acquisition in progress"
            | "continuing acquisition"
            | "configuration hash MD5:"
            | "Start of raw data processing"
            | "Start of interactive peak picking"
            | "End of interactive peak picking"
            | "Delete all peak picking regions"
            | "Delete peaks within defined region"
            | "POWCHK enabled, PULCHK disabled,"
            | "mdd: parameter modification due to missing license"
            | "Mdd_mod = cs Mdd_CsALG = ist Mdd_CsVE = false"
            | "processed data deleted due to failure in command"
            | "raw data deleted by zg"
            | "processed data deleted by rpar LCZG all remove=yes"
            | "raw data deleted by rpar LCZG all remove=yes"
            | "apk"
            | "apk0"
            | "apk1"
            | "apbk"
            | "apbk -n"
            | "apkm"
            | "apkm, pseudo-2D mode"
            | "apkm, with cosy_flag=true"
            | "apks"
            | "ht"
            | "nm"
            | "sref"
            | "sigreg"
            | "xht2"
            | "rhpp from"
            | "rvpp from"
            | "user comment:"
    ) {
        return true;
    }

    if let Some(rest) = line.strip_prefix("started at ") {
        let ts_part = rest
            .strip_suffix(", POWCHK enabled, PULCHK disabled,")
            .or_else(|| rest.strip_suffix(", POWCHK disabled, PULCHK disabled,"))
            .or_else(|| rest.strip_suffix(", POWCHK enabled, PULCHK enabled,"))
            .or_else(|| rest.strip_suffix(','))
            .unwrap_or(rest);
        return timestamp_prefix_len(ts_part) == Some(ts_part.len());
    }

    if let Some(rest) = line
        .strip_prefix("completed at ")
        .or_else(|| line.strip_prefix("acquisition aborted at "))
        .or_else(|| line.strip_prefix("terminated by command 'stop' at "))
    {
        return timestamp_prefix_len(rest) == Some(rest.len());
    }

    if let Some(rest) = line.strip_prefix("created by ") {
        return matches!(rest, "zg" | "go" | "topspin" | "rga");
    }

    if let Some(rest) = line
        .strip_prefix("data hash MD5: ")
        .or_else(|| line.strip_prefix("double data hash MD5: "))
        .or_else(|| line.strip_prefix("fid double data hash MD5: "))
        .or_else(|| line.strip_prefix("file hash MD5: "))
    {
        return is_audit_size_expr(rest);
    }

    if let Some(rest) = line.strip_suffix("D Peak picking") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }

    if let Some(rest) = line
        .strip_prefix("MLCommands store ")
        .and_then(|s| s.strip_suffix("r file"))
    {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }

    if let Some(rest) = line
        .strip_prefix("apkm, pseudo")
        .and_then(|s| s.strip_suffix("D mode"))
    {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }

    if let Some(rest) = line
        .strip_prefix("au_getlcosy used integrals for SW determination for ")
        .and_then(|s| s.strip_suffix("D dataset"))
    {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }

    if let Some(rest) =
        line.strip_prefix("processed data deleted by change of processing dimension from ")
        && let Some((a, b)) = rest.split_once("D to ")
        && let Some(b) = b.strip_suffix('D')
    {
        return !a.is_empty()
            && a.bytes().all(|c| c.is_ascii_digit())
            && !b.is_empty()
            && b.bytes().all(|c| c.is_ascii_digit());
    }

    if let Some(rest) = line
        .strip_prefix("Spectrum calibrated, OFFSET was set. Old value: ")
        .or_else(|| line.strip_prefix("Spectrum calibrated, SF was set. Old value: "))
        && let Some((old_v, after_old)) = rest.split_once(" New value: ")
        && let Some((new_v, tail)) = after_old.split_once(". Peak list modified: ")
    {
        return is_number_token(old_v.trim_ascii())
            && is_number_token(new_v.trim_ascii())
            && matches!(tail, "Yes" | "No");
    }

    if let Some(rest) = line.strip_prefix("DEFINE ") {
        return is_bracket_pair(rest);
    }
    if let Some(rest) = line
        .strip_prefix("INTEGRAL DEFINE ")
        .or_else(|| line.strip_prefix("INTEGRAL DELETE "))
    {
        return is_bracket_pair(rest);
    }
    if let Some(rest) = line.strip_prefix("INTEGRAL CALIBRATE ") {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return toks.len() == 2 && is_bracket_pair(toks[0]) && is_number_token(toks[1]);
    }
    if let Some(rest) = line.strip_prefix("INTEGRAL SPLIT ") {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return toks.len() == 2 && is_bracket_pair(toks[0]) && is_bracket_pair(toks[1]);
    }

    if let Some(rest) = line.strip_prefix("bcm ") {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return !toks.is_empty() && toks.iter().all(|t| is_number_token(t));
    }

    if let Some(rest) = line.strip_prefix("mulc DC = ") {
        return is_number_token(rest.trim_ascii());
    }
    if let Some(rest) = line
        .strip_prefix("add DC = ")
        .and_then(|s| s.strip_suffix(" of"))
        && let Some((a, b)) = rest.split_once(" DATMOD = ")
    {
        return is_number_token(a.trim_ascii()) && is_number_token(b.trim_ascii());
    }

    if let Some(rest) = line.strip_prefix("new/edc ") {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return !toks.is_empty()
            && toks.iter().all(|t| {
                t.strip_prefix("EXPNO=")
                    .or_else(|| t.strip_prefix("PROCNO="))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            });
    }

    if let Some(rest) = line
        .strip_prefix("rsc ")
        .or_else(|| line.strip_prefix("rsr "))
        .and_then(|s| s.strip_suffix(" from"))
    {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }

    if let Some(rest) = line
        .strip_prefix("f1projn ")
        .or_else(|| line.strip_prefix("f1projp "))
        .or_else(|| line.strip_prefix("f2projn "))
        .or_else(|| line.strip_prefix("f2projp "))
        .and_then(|s| s.strip_suffix(" from"))
    {
        let toks: Vec<&str> = rest.split_ascii_whitespace().collect();
        return toks.len() == 2 && toks.iter().all(|t| is_number_token(t));
    }

    is_exact_audit_proc_cmd(line)
}

fn is_audit_size_expr(s: &str) -> bool {
    let parts: Vec<&str> = s.split('*').map(str::trim_ascii).collect();
    (parts.len() == 1 || parts.len() == 2) && parts.iter().all(|p| is_size_token(p))
}

fn is_size_token(tok: &str) -> bool {
    let base = tok.strip_suffix('K').unwrap_or(tok);
    !base.is_empty() && base.bytes().all(|b| b.is_ascii_digit())
}

fn is_bracket_pair(tok: &str) -> bool {
    let Some(inner) = tok.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return false;
    };
    let Some((a, b)) = inner.split_once(';') else {
        return false;
    };
    is_number_token(a) && is_number_token(b)
}

fn is_exact_audit_proc_cmd(line: &str) -> bool {
    let toks: Vec<&str> = line.split_ascii_whitespace().collect();
    let Some(&cmd) = toks.first() else {
        return false;
    };
    if !matches!(
        cmd,
        "abs"
            | "abs1"
            | "abs2"
            | "absf"
            | "ef"
            | "efp"
            | "em"
            | "ft"
            | "mc2"
            | "pk"
            | "pk2"
            | "xf1"
            | "xf2"
            | "xfb"
            | "dosy2d"
    ) {
        return false;
    }
    toks[1..].iter().all(|&tok| {
        is_number_token(tok)
            || is_size_token(tok)
            || matches!(
                tok,
                "=" | "n"
                    | "same"
                    | "nodisp"
                    | "nd0d"
                    | "nd2d"
                    | "td1"
                    | "fgphup"
                    | "F1:"
                    | "F2:"
                    | "F3:"
                    | "ABSG"
                    | "ABSF1"
                    | "ABSF2"
                    | "LB"
                    | "FT_mod"
                    | "PKNL"
                    | "SI"
                    | "STSR"
                    | "STSI"
                    | "ME_mod"
                    | "NCOEF"
                    | "PHC0"
                    | "PHC1"
                    | "WDW"
                    | "SSB"
                    | "FCOR"
                    | "BC_mod"
                    | "BCFW"
                    | "COROFFS"
                    | "MC2"
                    | "PH_mod"
                    | "TDeff"
                    | "Method"
                    | "PC"
                    | "F1mode"
                    | "Scale"
                    | "Nexp"
                    | "I0"
                    | "I0min"
                    | "I0max"
                    | "I1"
                    | "I1min"
                    | "I1max"
                    | "D1"
                    | "D1min"
                    | "D1max"
                    | "Bvary"
                    | "Peaks"
                    | "Linear"
                    | "Logarithmic"
            )
    })
}

pub(crate) fn is_masked_placeholder(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c == b'X')
}

pub(crate) fn is_filesystem_path(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('/')
        || s.starts_with('\\')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\'))
}

pub(crate) fn is_md5_spaced_hex(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 47 {
        return false;
    }
    b.iter().enumerate().all(|(i, &c)| {
        if i % 3 == 2 {
            c == b' '
        } else {
            c.is_ascii_hexdigit()
        }
    })
}

/// Matches `YYYY-MM-DD HH:MM:SS[.fff] [+-]ZZZZ` followed by whitespace and a `login@HOST` stamp,
/// returning `(timestamp_len, login_start_offset)`.
pub(crate) fn parse_stamp_parts(s: &str) -> Option<(usize, usize)> {
    let ts_len = timestamp_prefix_len(s)?;
    let rest = &s[ts_len..];
    let ws = rest
        .bytes()
        .take_while(|&c| c == b' ' || c == b'\t')
        .count();
    if ws == 0 || ws == rest.len() {
        return None;
    }
    Some((ts_len, ts_len + ws))
}

pub(crate) fn timestamp_prefix_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() < 25 {
        return None;
    }
    let valid_dt = b[4] == b'-'
        && b[7] == b'-'
        && matches!(b[10], b' ' | b'T')
        && b[13] == b':'
        && b[16] == b':'
        && b[..19]
            .iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 4 | 7 | 10 | 13 | 16) || c.is_ascii_digit());
    if !valid_dt {
        return None;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let frac_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == frac_start {
            return None;
        }
    }
    if b.get(i) == Some(&b' ') {
        i += 1;
    }
    if i + 5 > b.len() {
        return None;
    }
    if !matches!(b[i], b'+' | b'-') || !b[i + 1..i + 5].iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(i + 5)
}

fn array_spec_end(val: &str) -> Option<usize> {
    let rest = val.strip_prefix("(0..")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    if rest.as_bytes().get(digits) != Some(&b')') {
        return None;
    }
    Some(4 + digits + 1)
}

pub(crate) fn is_number_token(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let b = s.as_bytes();
    let mut i = 0usize;
    if matches!(b[i], b'+' | b'-') {
        i += 1;
    }
    let mut digits = 0usize;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if i < b.len() && matches!(b[i], b'e' | b'E') {
        i += 1;
        if i < b.len() && matches!(b[i], b'+' | b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == b.len()
}

fn split_inline_comment(text: &str, start: usize, end: usize) -> (usize, Option<usize>) {
    if let Some(rel) = text[start..end].find("$$") {
        (start + rel, Some(start + rel))
    } else {
        (end, None)
    }
}

pub(crate) fn line_bounds(data: &[u8], start: usize) -> (usize, usize) {
    let mut i = start;
    while i < data.len() && data[i] != b'\n' && data[i] != b'\r' {
        i += 1;
    }
    let next = if i < data.len() {
        if data[i] == b'\r' && i + 1 < data.len() && data[i + 1] == b'\n' {
            i + 2
        } else {
            i + 1
        }
    } else {
        i
    };
    (i, next)
}

pub(crate) fn skip_hws(data: &[u8], mut pos: usize, end: usize) -> usize {
    while pos < end && matches!(data[pos], b' ' | b'\t') {
        pos += 1;
    }
    pos
}

pub(crate) fn rtrim_hws(data: &[u8], start: usize, mut end: usize) -> usize {
    while end > start && matches!(data[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    end
}

fn skip_ws_and_newlines(data: &[u8], mut pos: usize) -> usize {
    while pos < data.len() && matches!(data[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}
