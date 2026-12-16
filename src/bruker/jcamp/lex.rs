pub(crate) fn is_filesystem_path(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('/')
        || s.starts_with('\\')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\'))
}

pub(crate) fn acqus_dir(path: &str) -> Option<&str> {
    let dir = path.trim().strip_suffix("/acqus")?;
    let b = dir.as_bytes();
    let absolute = dir.starts_with('/')
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/');
    (absolute && !dir.contains(char::is_whitespace)).then_some(dir)
}

pub(crate) fn is_md5_spaced_hex(b: &[u8]) -> bool {
    b.len() == 47
        && b.iter().enumerate().all(|(i, &c)| {
            if i % 3 == 2 {
                c == b' '
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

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

pub(crate) fn array_spec_end(val: &str) -> Option<usize> {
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

pub(super) fn ascii_copy(data: &[u8]) -> String {
    data.iter()
        .map(|&b| if b.is_ascii() { char::from(b) } else { '?' })
        .collect()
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

pub(crate) fn tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    text.split(|c: char| c.is_ascii_whitespace())
        .filter_map(move |token| {
            let start = at;
            at += token.len() + 1;
            (!token.is_empty()).then_some((start, token))
        })
}

pub(super) fn split_inline_comment(text: &str, start: usize, end: usize) -> (usize, Option<usize>) {
    if let Some(rel) = text[start..end].find("$$") {
        (start + rel, Some(start + rel))
    } else {
        (end, None)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) next: usize,
}

impl Line {
    pub(crate) fn at(data: &[u8], start: usize) -> Self {
        let (end, next) = line_bounds(data, start);
        Self { start, end, next }
    }
}

pub(crate) fn lines(data: &[u8], from: usize) -> impl Iterator<Item = Line> + '_ {
    let at = move |start: usize| (start < data.len()).then(|| Line::at(data, start));
    std::iter::successors(at(from), move |line| at(line.next))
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

pub(super) fn skip_ws_and_newlines(data: &[u8], mut pos: usize) -> usize {
    while pos < data.len() && matches!(data[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}
