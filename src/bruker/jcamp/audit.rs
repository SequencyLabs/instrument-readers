use super::*;

pub(super) fn parse_audit_trail_header_and_entries(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    val_ws_end: usize,
    line_end: usize,
    next_pos: usize,
) -> Result<()> {
    emit_jcamp_key_header(b, data, "AUDIT TRAIL", val_ws_end)?;
    b.emit_string(rtrim_hws(data, val_ws_end, line_end), StringRole::Text)?;
    b.emit_whitespace(next_pos)?;
    parse_audit_entries(b, text, data, next_pos)
}

pub(super) fn parse_audit_entries(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    mut pos: usize,
) -> Result<()> {
    while pos < data.len() {
        let here = Line::at(data, pos);
        let Line {
            end: le, next: np, ..
        } = here;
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
            parse_dollar_comment(b, text, here)?;
            pos = np;
            continue;
        }
        if line.starts_with('(') {
            pos = parse_one_audit_tuple(b, text, data, pos)?;
            continue;
        }
        if !parse_plain_audit_line(b, text, pos, le, np)? {
            b.text_row(here, StringRole::Text)?;
        }
        pos = np;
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
        return Err(malformed(start, "missing audit entry number"));
    }
    b.emit_number(cur)?;

    for field in 0..5 {
        cur = expect_comma_open_angle(b, data, cur)?;
        let close = find_angle_close_single_line(data, cur)
            .ok_or_else(|| malformed(cur, "unterminated audit tuple field"))?;
        let role = if field == 1 {
            StringRole::AuditWho
        } else {
            StringRole::Text
        };
        b.emit_string(close, role)?;
        b.emit_fixed(b">")?;
        cur = close + 1;
    }

    cur = skip_ws_and_newlines(data, cur);
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b',') {
        return Err(malformed(cur, "expected ',' before audit WHAT field"));
    }
    b.emit_fixed(b",")?;
    cur += 1;
    cur = skip_ws_and_newlines(data, cur);
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b'<') {
        return Err(malformed(cur, "expected '<' opening audit WHAT field"));
    }
    b.emit_fixed(b"<")?;
    cur += 1;

    let close_gt = find_audit_what_close(data, cur)
        .ok_or_else(|| malformed(cur, "unterminated audit WHAT field"))?;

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
            b.emit_string(lead_end + end_rel, StringRole::Text)?;
            b.emit_fixed(b"TITLE_END")?;
            b.emit_string(trimmed_end, StringRole::Text)?;
            b.emit_whitespace(end)?;
            return Ok(false);
        }
        b.emit_string(trimmed_end, StringRole::Text)?;
        b.emit_whitespace(end)?;
        return Ok(true);
    }
    if let Some(after_title) = line.strip_prefix("TITLE=") {
        let body_start = lead_end + "TITLE=".len();
        b.emit_whitespace(lead_end)?;
        b.emit_fixed(b"TITLE=")?;
        if let Some(end_rel) = after_title.find("TITLE_END") {
            b.emit_string(body_start + end_rel, StringRole::Text)?;
            b.emit_fixed(b"TITLE_END")?;
            b.emit_string(trimmed_end, StringRole::Text)?;
            b.emit_whitespace(end)?;
            return Ok(false);
        }
        b.emit_string(trimmed_end, StringRole::Text)?;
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

    if !line.starts_with("on data set with UUID ") && line.contains("by user '") {
        return parse_by_user_line(b, text, lead_end, trimmed_end, end);
    }

    b.emit_string(trimmed_end, StringRole::Text)?;
    b.emit_whitespace(end)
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
        return Err(malformed(start, "malformed by-user audit line"));
    };
    let user_start = start + by_idx + "by user '".len();
    b.emit_string(user_start, StringRole::Text)?;
    let user_end = line[user_start - start..]
        .find('\'')
        .map_or(trimmed_end, |q| user_start + q);
    b.emit_string(user_end, StringRole::AuditWho)?;
    b.emit_string(trimmed_end, StringRole::Text)?;
    b.emit_whitespace(line_end)
}
