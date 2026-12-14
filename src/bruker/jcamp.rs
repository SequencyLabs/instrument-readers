use crate::bruker::types::{BrukerFileKind, ParsedBrukerFile, SpanBuilder, StringRole};
use crate::bruker::{malformed, utf8};
use crate::error::Result;

mod audit;
mod lex;

use audit::*;
pub(crate) use lex::*;

pub(crate) fn parse_jcamp_file(data: &[u8]) -> Result<ParsedBrukerFile> {
    let ascii;
    let (text, foreign) = match std::str::from_utf8(data) {
        Ok(text) => (text, false),
        Err(_) => {
            ascii = ascii_copy(data);
            (ascii.as_str(), true)
        }
    };
    let mut b = SpanBuilder::new(data);
    b.set_foreign(foreign);
    let mut is_audit = false;
    let mut ended = false;
    let mut pos = 0usize;

    while pos < data.len() {
        let here = Line::at(data, pos);
        let Line {
            end: line_end,
            next: next_pos,
            ..
        } = here;
        let line = &text[pos..line_end];

        if line.is_empty() || line.bytes().all(|c| c == b' ' || c == b'\t') {
            b.emit_whitespace(next_pos)?;
            pos = next_pos;
            continue;
        }

        if line.starts_with("$$") {
            b.mark("$$", pos);
            parse_dollar_comment(&mut b, text, here)?;
            pos = next_pos;
            continue;
        }

        if ended {
            return Err(malformed(pos, "content after ##END="));
        }

        if line.starts_with("##") {
            let after_hashes = pos + 2;
            let rest = &text[after_hashes..line_end];
            let eq = rest.find('=');
            let name = &data[after_hashes..after_hashes + eq.unwrap_or(rest.len())];
            let key: String = if foreign {
                name.trim_ascii().iter().map(|&c| char::from(c)).collect()
            } else {
                rest[..eq.unwrap_or(rest.len())].trim_ascii().to_owned()
            };
            b.mark(&key, eq.map_or(pos, |e| after_hashes + e + 1));
            if rest.trim_ascii() == "END" {
                b.emit_fixed(b"##")?;
                let end_start = skip_hws(data, b.pos(), line_end);
                b.emit_whitespace(end_start)?;
                b.emit_fixed(b"END")?;
                b.emit_whitespace(next_pos)?;
                ended = true;
                pos = next_pos;
                continue;
            }
            let Some(eq_rel) = rest.find('=') else {
                return Err(malformed(pos, "malformed JCAMP record without '='"));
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
                ended = true;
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

        return Err(malformed(pos, "unexpected JCAMP line"));
    }

    let kind = if is_audit {
        BrukerFileKind::AuditTrail
    } else {
        BrukerFileKind::Jcamp
    };
    b.finish(kind)
}

pub(crate) fn parse_standalone_audit(data: &[u8]) -> Result<ParsedBrukerFile> {
    let text = utf8(data, "audit file")?;
    let mut b = SpanBuilder::new(data);
    parse_audit_entries(&mut b, text, data, 0)?;
    b.finish(BrukerFileKind::AuditTrail)
}

fn emit_key_header(
    b: &mut SpanBuilder<'_>,
    data: &[u8],
    val_ws_end: usize,
    key: impl FnOnce(&mut SpanBuilder<'_>) -> Result<()>,
) -> Result<()> {
    b.emit_fixed(b"##")?;
    b.emit_whitespace(skip_hws(data, b.pos(), val_ws_end))?;
    key(b)?;
    b.emit_whitespace(skip_hws(data, b.pos(), val_ws_end))?;
    b.emit_fixed(b"=")?;
    b.emit_whitespace(val_ws_end)
}

fn emit_jcamp_key_header(
    b: &mut SpanBuilder<'_>,
    data: &[u8],
    key: &str,
    val_ws_end: usize,
) -> Result<()> {
    emit_key_header(b, data, val_ws_end, |b| b.emit_fixed(key.as_bytes()))
}

fn emit_private_key_header(
    b: &mut SpanBuilder<'_>,
    data: &[u8],
    param: &str,
    val_ws_end: usize,
) -> Result<()> {
    emit_key_header(b, data, val_ws_end, |b| {
        b.emit_fixed(b"$")?;
        b.emit_fixed(&data[b.pos()..b.pos() + param.len()])
    })
}

fn emit_array_spec(b: &mut SpanBuilder<'_>, data: &[u8], after_spec: usize) -> Result<()> {
    b.emit_fixed(b"(")?;
    for close in [&b".."[..], b")"] {
        let start = skip_hws(data, b.pos(), after_spec);
        b.emit_whitespace(start)?;
        let digits = data[start..after_spec]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        b.emit_number(start + digits)?;
        b.emit_whitespace(skip_hws(data, b.pos(), after_spec))?;
        b.emit_fixed(close)?;
    }
    b.emit_whitespace(after_spec)
}

fn emit_inline_comment(
    b: &mut SpanBuilder<'_>,
    data: &[u8],
    cmt_start: usize,
    line_end: usize,
) -> Result<()> {
    b.emit_whitespace(cmt_start)?;
    b.emit_fixed(b"$$")?;
    let body_start = skip_hws(data, b.pos(), line_end);
    b.emit_whitespace(body_start)?;
    b.emit_string(rtrim_hws(data, body_start, line_end), StringRole::Text)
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
            return Err(malformed(
                val_start,
                "unexpected trailing content on ##END=",
            ));
        }
        emit_inline_comment(b, data, val_start, rest_end)?;
    }
    b.emit_whitespace(next_pos)
}

fn parse_dollar_comment(b: &mut SpanBuilder<'_>, text: &str, line: Line) -> Result<()> {
    let data = text.as_bytes();
    b.emit_whitespace(skip_hws(data, line.start, line.end))?;
    b.emit_fixed(b"$$")?;
    let body_start = skip_hws(data, b.pos(), line.end);
    let body_end = rtrim_hws(data, body_start, line.end);
    let body = &text[body_start..body_end];
    b.emit_whitespace(body_start)?;
    if let Some((ts_len, login_rel)) = parse_stamp_parts(body) {
        b.emit_string(body_start + ts_len, StringRole::Timestamp)?;
        b.emit_whitespace(body_start + login_rel)?;
        b.emit_string(body_end, StringRole::LoginStamp)?;
    } else if is_filesystem_path(body) {
        b.emit_string(body_end, StringRole::Path)?;
    } else {
        b.emit_string(body_end, StringRole::Text)?;
    }
    b.emit_whitespace(line.next)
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
    emit_jcamp_key_header(b, data, key, val_start)?;
    b.emit_string(val_end, StringRole::Text)?;

    if let Some(cmt) = inline_cmt_start {
        emit_inline_comment(b, data, cmt, line_end)?;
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
    let val_end = rtrim_hws(data, val_start, line_end);
    let val = &text[val_start..val_end];

    if let Some(after_spec_rel) = array_spec_end(val) {
        if let Some(count) = val[4..after_spec_rel - 1]
            .parse::<usize>()
            .ok()
            .and_then(|last| last.checked_add(1))
        {
            b.mark_array(val_start + after_spec_rel, count);
        }
        let first = Line {
            start: val_start + after_spec_rel,
            end: line_end,
            next: next_pos,
        };
        return parse_jcamp_array(b, text, data, param, val_start, first);
    }

    if val.starts_with('<') {
        return parse_angle_scalar(b, text, data, param, val_start, line_end, next_pos);
    }

    emit_private_key_header(b, data, param, val_start)?;
    if matches!(val, "yes" | "no") {
        b.emit_fixed(val.as_bytes())?;
    } else if is_number_token(val) {
        b.emit_number(val_end)?;
    } else {
        b.emit_string(val_end, private_string_role(param))?;
    }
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
        emit_private_key_header(b, data, param, val_start)?;
        b.emit_fixed(b"<")?;
        b.emit_string(inner_end, private_string_role(param))?;
        b.emit_fixed(b">")?;
        return b.emit_whitespace(next_pos);
    }

    let role = private_string_role(param);
    emit_private_key_header(b, data, param, val_start)?;
    b.emit_fixed(b"<")?;
    let mut line = Line {
        start: inner_start,
        end: line_end,
        next: next_pos,
    };
    loop {
        if let Some(gt_rel) = text[line.start..line.end].find('>') {
            let gt_pos = line.start + gt_rel;
            if !text[gt_pos + 1..line.end].trim_ascii().is_empty() {
                return Err(malformed(
                    gt_pos,
                    format!("trailing content after '>' in ##${param}="),
                ));
            }
            b.emit_string(gt_pos, role)?;
            b.emit_fixed(b">")?;
            return b.emit_whitespace(line.next);
        }
        b.emit_string(line.end, role)?;
        b.emit_whitespace(line.next)?;
        if line.next >= data.len() {
            return Err(malformed(
                val_start,
                format!("unterminated '<' in ##${param}= starting"),
            ));
        }
        line = Line::at(data, line.next);
        if text[line.start..line.end].starts_with("##") {
            return Err(malformed(
                line.start,
                format!("unterminated '<' in ##${param}= before next record"),
            ));
        }
    }
}

fn parse_jcamp_array(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    param: &str,
    val_start: usize,
    first: Line,
) -> Result<()> {
    let rows: Vec<Line> = std::iter::once(first)
        .chain(lines(data, first.next).take_while(|line| {
            let row = &text[line.start..line.end];
            !row.starts_with("##") && !row.starts_with("$$")
        }))
        .collect();
    let strings = rows
        .iter()
        .map(|line| text[line.start..line.end].trim_ascii())
        .find(|row| !row.is_empty())
        .is_some_and(|row| row.starts_with('<'));
    emit_private_key_header(b, data, param, val_start)?;
    emit_array_spec(b, data, first.start)?;
    for line in rows {
        if strings {
            parse_string_array_line(b, text, data, param, line)?;
            continue;
        }
        let mut flags = false;
        for tok in text[line.start..line.end].split_ascii_whitespace() {
            if matches!(tok, "yes" | "no") {
                flags = true;
            } else if !is_number_token(tok) {
                return Err(malformed(
                    line.start,
                    format!("non-numeric token '{tok}' in numeric array ##${param}="),
                ));
            }
        }
        b.row(line, |b, end| {
            if flags {
                b.tokens(end, |b, end| match &data[b.pos()..end] {
                    flag @ (b"yes" | b"no") => b.emit_fixed(flag),
                    _ => b.emit_number(end),
                })
            } else {
                b.emit_numeric_array(end)
            }
        })?;
    }
    Ok(())
}

fn parse_string_array_line(
    b: &mut SpanBuilder<'_>,
    text: &str,
    data: &[u8],
    param: &str,
    line: Line,
) -> Result<()> {
    let Line {
        start: mut cur,
        end: line_end,
        next: next_pos,
    } = line;
    while cur < line_end {
        let ws_end = skip_hws(data, cur, line_end);
        b.emit_whitespace(ws_end)?;
        cur = ws_end;
        if cur >= line_end {
            break;
        }
        if data[cur] != b'<' {
            return Err(malformed(
                cur,
                format!("expected '<' in string array ##${param}="),
            ));
        }
        let Some(gt_rel) = text[cur + 1..line_end].find('>') else {
            return Err(malformed(
                cur,
                format!("unterminated '<' in string array ##${param}="),
            ));
        };
        let inner_start = cur + 1;
        let inner_end = inner_start + gt_rel;
        b.emit_fixed(b"<")?;
        b.emit_string(inner_end, StringRole::Text)?;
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
        return Err(malformed(
            val_start,
            format!("unsupported XYPOINTS/XYDATA spec '{spec}'"),
        ));
    }
    emit_jcamp_key_header(b, data, key, val_start)?;
    b.emit_fixed(spec.as_bytes())?;
    b.emit_whitespace(next_pos)?;
    for line in lines(data, next_pos) {
        let row = &text[line.start..line.end];
        if row.starts_with("##") || row.starts_with("$$") {
            break;
        }
        if !row
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .all(|tok| tok.is_empty() || is_number_token(tok))
        {
            return Err(malformed(line.start, "non-numeric XY data token"));
        }
        b.numeric_row(line)?;
    }
    Ok(())
}

fn expect_comma_open_angle(b: &mut SpanBuilder<'_>, data: &[u8], mut cur: usize) -> Result<usize> {
    cur = skip_hws(data, cur, data.len());
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b',') {
        return Err(malformed(cur, "expected ',' in audit tuple"));
    }
    b.emit_fixed(b",")?;
    cur += 1;
    cur = skip_hws(data, cur, data.len());
    b.emit_whitespace(cur)?;
    if data.get(cur) != Some(&b'<') {
        return Err(malformed(cur, "expected '<' in audit tuple"));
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

fn private_string_role(param: &str) -> StringRole {
    let user = ["USER", "USERA", "USERP"].iter().any(|p| {
        param
            .strip_prefix(p)
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
    });
    if user {
        StringRole::User
    } else {
        StringRole::Text
    }
}
