//! OpenLab report templates (`.rdl`): a field whose text starts with `=` is an expression, whose words a reader sees
//! are its string literals. Everything else in it, such as `Fields!SAMPLE_TYPE.Value`, is code, and so is a literal
//! that names something, such as `Fields.Item("SAMPLE_TYPE")` or a scope's data set.

use std::collections::BTreeSet;

use regex::Regex;

use crate::written::{Error, pattern};

/// A translation that changes a report template's code, or leaves an expression naming what the template does not
/// define.
pub const UNRESOLVED: &str = "a report template's expressions no longer resolve as they did";

/// What a field of a report template holds.
enum Field {
    /// Text a reader sees as it is written.
    Static,
    /// An expression, after its `=` at this offset.
    Expression(usize),
    /// An expression this module does not read, written with a character reference, such as `&#61;` for its `=` or
    /// `&#34;` for a quote: none of it is text.
    Opaque,
}

/// Each name the report template `text` gives something in a `Name` attribute, such as a field, a parameter, a data
/// set, or a text box, as XML reads it.
fn names(text: &str) -> BTreeSet<String> {
    let text = pattern!(Regex, r"(?s)<!--.*?-->").replace_all(text, "");
    pattern!(Regex, r#"\sName\s*=\s*(?:"([^"]*)"|'([^']*)')"#)
        .captures_iter(&text)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)))
        .map(|m| crate::html::unescape(m.as_str()).into_owned())
        .collect()
}

/// The text fields of a report template among its kept `fields` in `data`: each static field but a name (`named`),
/// and the inside of
/// each string literal of an expression that names nothing (`literals`). An expression whose quotes do not close,
/// or that it cannot read, gives none.
pub fn texts(data: &[u8], fields: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let names = names(&String::from_utf8_lossy(data));
    fields
        .into_iter()
        .flat_map(|(a, b)| match field(&data[a..b]) {
            Field::Static if named(&data[..a]) => Vec::new(),
            Field::Static => vec![(a, b)],
            Field::Opaque => Vec::new(),
            Field::Expression(at) => literals(&data[a + at..b], &names)
                .map(|(texts, _)| {
                    texts
                        .into_iter()
                        .map(|(s, e)| (a + at + s, a + at + e))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

/// The code of each expression among the kept fields of the report template `data`, with the inside of each of its
/// string literals left out, and the whole of one it cannot read (`Field::Opaque`); refused as `UNRESOLVED` when one
/// does not close, or names a field or a parameter, by `Fields!F` or `Fields.Item("F")`, as XML reads it, that the
/// template does not define. A translation that changes no code leaves each the same.
pub fn code(name: &str, data: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let whole = std::str::from_utf8(data).map_err(|_| Error::Refused(UNRESOLVED))?;
    let text = &*pattern!(Regex, r"(?s)<!--.*?-->").replace_all(whole, "");
    let defined = |tag: &str| -> BTreeSet<String> {
        pattern!(
            Regex,
            r#"<(Field|ReportParameter)\s+Name\s*=\s*(?:"([^"]*)"|'([^']*)')"#
        )
        .captures_iter(text)
        .filter(|c| &c[1] == tag)
        .filter_map(|c| c.get(2).or_else(|| c.get(3)))
        .map(|m| crate::html::unescape(m.as_str()).into_owned())
        .collect()
    };
    let (fields, parameters) = (defined("Field"), defined("ReportParameter"));
    let references = pattern!(
        Regex,
        r#"(?i)\b(Fields|Parameters)(?:!(\w+)|\s*\.\s*Item\s*\(\s*"((?:[^"]|"")*)"\s*\))"#
    );
    let mut out = Vec::new();
    for (a, b) in super::kept_fields(name, data)? {
        let code = match field(&data[a..b]) {
            Field::Static => continue,
            Field::Opaque => data[a..b].to_vec(),
            Field::Expression(at) => split(&data[a + at..b]).ok_or(Error::Refused(UNRESOLVED))?.1,
        };
        let read = named_by(&crate::html::unescape(&String::from_utf8_lossy(
            &data[a..b],
        )));
        for c in references.captures_iter(&read) {
            let named = c.get(2).or_else(|| c.get(3)).map_or("", |m| m.as_str());
            let defined = if c[1].eq_ignore_ascii_case("fields") {
                &fields
            } else {
                &parameters
            };
            if !defined.contains(&named.replace("\"\"", "\"")) {
                return Err(Error::Refused(UNRESOLVED));
            }
        }
        out.push(code);
    }
    Ok(out)
}

/// An expression, as XML reads it, with the inside of each string left out but an argument of `Item(`, so a label
/// such as "Cannot find Fields!X" names nothing, and `Fields.Item("X")` still names X. A string that does not close
/// runs to the end.
fn named_by(expression: &str) -> String {
    let mut out = String::with_capacity(expression.len());
    let mut rest = expression;
    while let Some(open) = rest.find('"') {
        let (code, after) = rest.split_at(open + 1);
        out.push_str(code);
        let mut end = 0;
        let bytes = after.as_bytes();
        while end < bytes.len() {
            if bytes[end] == b'"' {
                if bytes.get(end + 1) == Some(&b'"') {
                    end += 2;
                    continue;
                }
                break;
            }
            end += 1;
        }
        if pattern!(
            Regex,
            r"(?i)\b(?:Fields|Parameters)\s*\.\s*Item\s*\(\s*\x22$"
        )
        .is_match(&out)
        {
            out.push_str(&after[..end]);
        }
        rest = &after[end.min(after.len())..];
        if let Some(close) = rest.strip_prefix('"') {
            out.push('"');
            rest = close;
        } else {
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Whether the field that starts after `before` is a `Name` attribute, which defines what expressions name, so is no
/// text: a name in Chinese holds its artifact, since its translation would have to match each expression naming it.
fn named(before: &[u8]) -> bool {
    pattern!(regex::bytes::Regex, r#"\sName\s*=\s*["']$"#).is_match(before)
}

/// What a field's text holds: an expression when it starts with `=`, after spaces; opaque when XML reads it as one
/// but its bytes do not say so, or when it holds a character reference.
fn field(text: &[u8]) -> Field {
    let lead = text.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let read = crate::html::unescape(&String::from_utf8_lossy(text)).into_owned();
    let expression = read.trim_start().starts_with('=');
    if text.get(lead) == Some(&b'=') && !text.windows(2).any(|w| w == b"&#") {
        Field::Expression(lead + 1)
    } else if expression || (text.get(lead) == Some(&b'=')) {
        Field::Opaque
    } else {
        Field::Static
    }
}

/// An expression's literals that are text, as spans (`split`), and its code with every other literal kept whole: one
/// whose text is a name the template gives (`names`), or that is an argument of `Item(`, names something.
fn literals(expression: &[u8], names: &BTreeSet<String>) -> Option<Split> {
    let (spans, _) = split(expression)?;
    let (mut texts, mut code, mut at) = (Vec::new(), Vec::new(), 0);
    for (s, e) in spans {
        let before = &expression[at..s];
        let open = if before.ends_with(b"&quot;") { 6 } else { 1 };
        let lead = String::from_utf8_lossy(&before[..before.len() - open]);
        let item = pattern!(Regex, r"(?i)\bItem\s*\(\s*$").is_match(&lead);
        let inside =
            crate::html::unescape(&String::from_utf8_lossy(&expression[s..e])).into_owned();
        code.extend_from_slice(before);
        if item || names.contains(&inside) {
            code.extend_from_slice(&expression[s..e]);
        } else {
            texts.push((s, e));
        }
        at = e;
    }
    code.extend_from_slice(&expression[at..]);
    Some((texts, code))
}

/// The length of the quote at the start of `text`, as XML writes one, or 0.
fn quote(text: &[u8]) -> usize {
    if text.starts_with(b"\"") {
        1
    } else if text.starts_with(b"&quot;") {
        6
    } else {
        0
    }
}

/// An expression's string literals and its code (`split`).
type Split = (Vec<(usize, usize)>, Vec<u8>);

/// An expression's string literals, as the span inside each pair of quotes (a doubled quote is a quote inside one),
/// and its code with each literal left empty. None when a literal does not close.
fn split(expression: &[u8]) -> Option<Split> {
    let (mut literals, mut code) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < expression.len() {
        let open = quote(&expression[i..]);
        if open == 0 {
            code.push(expression[i]);
            i += 1;
            continue;
        }
        let start = i + open;
        let mut j = start;
        loop {
            if j >= expression.len() {
                return None;
            }
            let close = quote(&expression[j..]);
            if close == 0 {
                j += 1;
                continue;
            }
            let again = quote(&expression[j + close..]);
            if again > 0 {
                j += close + again;
                continue;
            }
            literals.push((start, j));
            code.extend_from_slice(b"\"\"");
            i = j + close;
            break;
        }
    }
    Some((literals, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expression_gives_the_inside_of_each_literal() {
        let e = br#"Choose(Fields!T.Value, "a", "b ""c""", &quot;d&quot;)"#;
        let (literals, code) = split(e).unwrap();
        let inside: Vec<&[u8]> = literals.iter().map(|&(a, b)| &e[a..b]).collect();
        assert_eq!(inside, [&b"a"[..], b"b \"\"c\"\"", b"d"]);
        assert_eq!(code, br#"Choose(Fields!T.Value, "", "", "")"#);
        assert_eq!(split(br#"Format("x)"#), None);
    }
}
