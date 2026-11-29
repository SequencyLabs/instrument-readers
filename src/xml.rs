//! Shared `roxmltree` parsing and query helpers.

use std::borrow::Cow;

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use roxmltree::{Document, Node, ParsingOptions};

pub(crate) fn parse_xml(text: &str) -> Result<Document<'_>, roxmltree::Error> {
    let cleaned = text.trim_end_matches('\0').trim_start();
    Document::parse_with_options(
        cleaned,
        ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        },
    )
}

pub(crate) fn text_content<'a>(node: Node<'a, 'a>) -> Cow<'a, str> {
    let mut texts = node
        .children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text());
    let Some(first) = texts.next() else {
        return Cow::Borrowed("");
    };
    let Some(second) = texts.next() else {
        return Cow::Borrowed(first);
    };
    let mut buf = String::with_capacity(first.len() + second.len());
    buf.push_str(first);
    buf.push_str(second);
    for part in texts {
        buf.push_str(part);
    }
    Cow::Owned(buf)
}

pub(crate) fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = text_content(node);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn elements<'a, 'input, 't>(
    node: Node<'a, 'input>,
    tag: &'t str,
) -> impl DoubleEndedIterator<Item = Node<'a, 'input>> + use<'a, 'input, 't> {
    node.descendants()
        .filter(move |n| n.is_element() && n.tag_name().name() == tag)
}

/// An XML file's text as Python's expat reads it: by its byte order mark, else the encoding its declaration names,
/// else UTF-8. `None` when its bytes are not text in that encoding, or the encoding takes more than a byte a
/// character and is not Unicode, which expat cannot read.
pub(crate) fn decode_xml(data: &[u8]) -> Option<Cow<'_, str>> {
    let (encoding, body) = if let Some(rest) = data.strip_prefix(b"\xEF\xBB\xBF") {
        (UTF_8, rest)
    } else if let Some(rest) = data.strip_prefix(b"\xFF\xFE") {
        (UTF_16LE, rest)
    } else if let Some(rest) = data.strip_prefix(b"\xFE\xFF") {
        (UTF_16BE, rest)
    } else if data.starts_with(b"<\0") {
        (UTF_16LE, data)
    } else if data.starts_with(b"\0<") {
        (UTF_16BE, data)
    } else {
        match declared_encoding(data) {
            None => (UTF_8, data),
            Some(label) if LATIN_1.iter().any(|l| label.eq_ignore_ascii_case(l)) => {
                return Some(Cow::Owned(crate::binary::latin_1(data)));
            }
            Some(label) => {
                let encoding = Encoding::for_label(label)?;
                if encoding != UTF_8
                    && encoding != UTF_16LE
                    && encoding != UTF_16BE
                    && !encoding.is_single_byte()
                {
                    return None;
                }
                (encoding, data)
            }
        }
    };
    encoding.decode_without_bom_handling_and_without_replacement(body)
}

const LATIN_1: [&[u8]; 5] = [b"iso-8859-1", b"latin-1", b"latin1", b"iso8859-1", b"l1"];

fn declared_encoding(data: &[u8]) -> Option<&[u8]> {
    let head = data.strip_prefix(b"<?xml")?;
    let declaration = &head[..memchr::memmem::find(head, b"?>")?];
    let at = memchr::memmem::find(declaration, b"encoding")?;
    let rest = declaration[at + 8..]
        .trim_ascii_start()
        .strip_prefix(b"=")?
        .trim_ascii_start();
    let (&quote, value) = rest.split_first()?;
    Some(&value[..value.iter().position(|&b| b == quote)?])
}

/// Parses an XML file's text ([`decode_xml`]) strictly, as `xml.etree.ElementTree.fromstring` does.
pub(crate) fn parse_strict(text: &str) -> Result<Document<'_>, roxmltree::Error> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        },
    )
}

/// The element children of `node` named `tag` in no namespace, as ElementTree's `iter` and `find` match a tag.
pub(crate) fn named_children<'a, 'input, 't>(
    node: Node<'a, 'input>,
    tag: &'t str,
) -> impl Iterator<Item = Node<'a, 'input>> + use<'a, 'input, 't> {
    node.children().filter(move |n| is_named(*n, tag))
}

/// `node` and its descendants named `tag` in no namespace, in document order, as ElementTree's `iter`.
pub(crate) fn named_descendants<'a, 'input, 't>(
    node: Node<'a, 'input>,
    tag: &'t str,
) -> impl Iterator<Item = Node<'a, 'input>> + use<'a, 'input, 't> {
    node.descendants().filter(move |n| is_named(*n, tag))
}

fn is_named(node: Node<'_, '_>, tag: &str) -> bool {
    node.is_element() && node.tag_name().namespace().is_none() && node.tag_name().name() == tag
}

/// The first element down `path` from `node`, a child at each step, as ElementTree's `find("a/b/c")`.
pub(crate) fn find_path<'a, 'input>(
    node: Node<'a, 'input>,
    path: &[&str],
) -> Option<Node<'a, 'input>> {
    let Some((first, rest)) = path.split_first() else {
        return Some(node);
    };
    named_children(node, first).find_map(|child| find_path(child, rest))
}

/// The text before an element's first child element, as ElementTree's `text` holds it: comments and processing
/// instructions drop out.
pub(crate) fn leading_text(node: Node<'_, '_>) -> String {
    node.children()
        .take_while(|c| !c.is_element())
        .filter_map(|c| c.text().filter(|_| c.is_text()))
        .collect()
}

/// ElementTree's `findtext(path)`: the leading text of the first element down `path`, `None` when there is none.
pub(crate) fn find_text(node: Node<'_, '_>, path: &[&str]) -> Option<String> {
    find_path(node, path).map(leading_text)
}
