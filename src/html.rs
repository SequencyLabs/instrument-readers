//! Python's `html.unescape`: the rules of CPython's `_replace_charref` on htmlize's table of HTML named references,
//! which is the WHATWG list Python's `html.entities.html5` holds.

use std::borrow::Cow;

use encoding_rs::WINDOWS_1252;

/// `text` with its character references replaced exactly as Python's `html.unescape` replaces them.
pub(crate) fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let used = numeric(rest, &mut out).or_else(|| named(rest, &mut out));
        match used {
            Some(used) => rest = &rest[used..],
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// A `#123;` or `#x7b;` reference at the start of `after`, its `;` optional: pushes what it stands for and returns
/// how many bytes it takes.
fn numeric(after: &str, out: &mut String) -> Option<usize> {
    let (radix, digits_at) = match after.as_bytes() {
        [b'#', b'x' | b'X', ..] => (16, 2),
        [b'#', ..] => (10, 1),
        _ => return None,
    };
    let digits = &after[digits_at..];
    let len = digits
        .bytes()
        .take_while(|b| char::from(*b).is_digit(radix))
        .count();
    if len == 0 {
        return None;
    }
    let number = digits[..len].bytes().fold(0u32, |n, b| {
        n.saturating_mul(radix)
            .saturating_add(char::from(b).to_digit(radix).unwrap_or(0))
            .min(0x11_0000)
    });
    match number {
        0 => out.push('\u{fffd}'),
        0x0d => out.push('\r'),
        0x80..=0x9f => out.push_str(&WINDOWS_1252.decode_without_bom_handling(&[number as u8]).0),
        0xd800..=0xdfff | 0x11_0000.. => out.push('\u{fffd}'),
        0x01..=0x08 | 0x0b | 0x0e..=0x1f | 0x7f | 0xfdd0..=0xfdef => {}
        n if n & 0xfffe == 0xfffe => {}
        n => out.extend(char::from_u32(n)),
    }
    Some(digits_at + len + usize::from(digits[len..].starts_with(';')))
}

/// A named reference at the start of `after`: up to 32 characters but tab, line feed, form feed, space, `<`, `&`,
/// `#` and `;`, then `;` if one follows. Pushes the reference's text, or the text of its longest prefix of two
/// characters or more that names one and the rest as written, or the whole as written. Returns how many bytes it
/// takes, `None` when no character can start a name.
fn named(after: &str, out: &mut String) -> Option<usize> {
    let mut ends: Vec<usize> = after
        .char_indices()
        .take_while(|&(_, c)| !matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';'))
        .take(32)
        .map(|(at, c)| at + c.len_utf8())
        .collect();
    let &end = ends.last()?;
    if after[end..].starts_with(';') {
        ends.push(end + 1);
    }
    let whole = ends.pop()?;
    let entity = |end: usize| {
        htmlize::ENTITIES
            .get(format!("&{}", &after[..end]).as_bytes())
            .copied()
    };
    let (value, used) = entity(whole)
        .map(|value| (value, whole))
        .or_else(|| {
            ends.iter()
                .skip(1)
                .rev()
                .find_map(|&end| entity(end).map(|value| (value, end)))
        })
        .unwrap_or((b"&", 0));
    out.push_str(std::str::from_utf8(value).unwrap_or_default());
    out.push_str(&after[used..whole]);
    Some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each case as Python's `html.unescape` gives it.
    #[test]
    fn references_unescape_as_python_unescapes_them() {
        for (text, python) in [
            ("a &amp; b &lt;c&gt; &quot;", "a & b <c> \""),
            ("&amp &ampx &amp;x &AMP; &Amp;", "& &x &x & &Amp;"),
            ("&notit; &notin; &not", "¬it; ∉ ¬"),
            ("&l &lt &ltx &nbspx;", "&l < <x \u{a0}x;"),
            ("&#65;&#x41;&#X41&#0065;", "AAAA"),
            ("&#0;&#13;&#x80;&#x81;&#x9f;", "\u{fffd}\r€\u{81}Ÿ"),
            (
                "[&#x1;&#x7f;&#xb;&#xfffe;&#xfdd0;&#x1fffe;&#x10ffff;]",
                "[]",
            ),
            (
                "&#xd800;&#x110000;&#99999999999999999999;",
                "\u{fffd}\u{fffd}\u{fffd}",
            ),
            ("&#; &#x; &#xg; & &; &<", "&#; &#x; &#xg; & &; &<"),
            ("&Tab;&NewLine;&nGg;", "\t\n\u{22d9}\u{338}"),
            (
                "&abcdefghijklmnopqrstuvwxyz012345;&ltabcdefghijklmnopqrstuvwxyz0123456;",
                "&abcdefghijklmnopqrstuvwxyz012345;<abcdefghijklmnopqrstuvwxyz0123456;",
            ),
            ("&ébc; &ltébc", "&ébc; <ébc"),
        ] {
            assert_eq!(unescape(text), python, "{text}");
        }
    }
}
