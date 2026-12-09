//! Pure-Rust reader for plain-text UV-Vis exports
//! (`.all`, `.sca`, `.xls`, and `.txt`).
//!
//! Each export format is parsed line by line and column by column from byte `0` to `EOF`,
//! assigning every byte to a typed [`ByteSpan`]. Unknown headers, mismatched column counts,
//! non-numeric measurement cells, invalid UTF-8 bytes, or trailing garbage fail closed with
//! the exact byte offset. Raw GBK `.sca` and `.xls` exports must be decoded to UTF-8 before
//! calling [`parse_document`].

use crate::binary::decode_text_auto;
use crate::document::Encoding;
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat, prominent_peaks};

/// One UV-Vis absorbance peak (strictly numeric wavelength in nm and absorbance).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct UvPeak {
    pub nm: f64,
    pub absorbance: f64,
}

/// Strictly ASCII header metadata from a UV `.txt` spectrum export (drops sample name for PII safety).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct UvTextHeader {
    pub mode: String,
    pub acquired_at: String,
}

/// Parsed tabular UV-Vis export with ascending wavelengths and one absorbance column per scan.
#[derive(Debug, Clone, PartialEq)]
pub struct UvTextTable {
    /// Ascending wavelengths in nanometers.
    pub wavelengths: Vec<f64>,
    /// Absorbance columns in column-major order (`num_scans` vectors of length `wavelengths.len()`).
    pub scans: Vec<Vec<f64>>,
}

/// Which UV text export sub-format a file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UvTextKind {
    /// Multi-scan tab-separated wavelength table (`.all`).
    All,
    /// Peak/valley summary table (`.sca`).
    Sca,
    /// Single-scan tab-separated spectrum table saved with a `.xls` extension (really text).
    Xls,
    /// Comma-separated spectrum export with 3-line metadata header (`.txt`).
    Txt,
}

/// Text encoding detected for a UV text export buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    /// Pure 7-bit ASCII text.
    Ascii,
    /// UTF-8 text (for example a GBK `.sca` or `.xls` once decoded).
    Utf8,
}

/// Semantic role of a string token within a UV text export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    /// Column header label (such as `No.`, `WL(nm)`, or Chinese column names in `.sca`/`.xls`).
    ColumnHeader,
    /// Fixed mode or peak/valley type keyword (`SPECTRUM`, `A`, `T`, `E`, `Apex`, `Vale`, `Label`, `_`).
    Keyword,
    /// Timestamp token (`HH:MM:SS:mmm` in `.xls` or `#YYYY-MM-DD HH:MM:SS#` in `.txt`).
    Timestamp,
    /// Lab-typed sample name or sample ID (column 1 in `.xls`, line 1 in `.txt`).
    SampleName,
}

/// High-level byte classification assigned to every byte range of a UV text export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Delimiters (`\t`, `,`, `\r`, `\n`), padding spaces, or blank cells.
    Fixed,
    /// ASCII integer or floating-point number cell.
    Number,
    /// String token with encoding and semantic role.
    String(StringEncoding, StringRole),
}

/// One typed, non-empty byte span within a UV text export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

/// One typed string token extracted during parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub role: StringRole,
}

/// Complete byte-for-byte structured parse of a UV text export (`.all`, `.sca`, `.xls`, `.txt`).
#[derive(Debug, Clone)]
pub struct ParsedUvText {
    pub kind: UvTextKind,
    pub encoding: StringEncoding,
    pub doc_len: usize,
    pub row_count: usize,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
}

impl ParsedUvText {
    /// Verifies that `self.spans` partitions `[0..self.doc_len)` with no gaps and no overlaps.
    pub fn verify_full_coverage(&self) -> Result<()> {
        match crate::binary::coverage_gap(self.spans.iter().map(|s| (s.start, s.end)), self.doc_len)
        {
            Some(why) => Err(InstrumentError::InvalidUvText(why)),
            None => Ok(()),
        }
    }
}

fn err(offset: usize, msg: impl std::fmt::Display) -> InstrumentError {
    InstrumentError::InvalidUvText(format!("UV text byte {offset}: {msg}"))
}

fn is_ascii_int(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit)
}

fn is_ascii_float(bytes: &[u8]) -> bool {
    if bytes.is_empty() || !bytes.is_ascii() {
        return false;
    }
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .is_some_and(f64::is_finite)
}

fn is_clock_time(bytes: &[u8]) -> bool {
    bytes.len() == 12
        && bytes[2] == b':'
        && bytes[5] == b':'
        && bytes[8] == b':'
        && bytes[0..2].iter().all(u8::is_ascii_digit)
        && bytes[3..5].iter().all(u8::is_ascii_digit)
        && bytes[6..8].iter().all(u8::is_ascii_digit)
        && bytes[9..12].iter().all(u8::is_ascii_digit)
}

fn is_hash_timestamp(bytes: &[u8]) -> bool {
    bytes.len() == 21
        && bytes[0] == b'#'
        && bytes[20] == b'#'
        && bytes[5] == b'-'
        && bytes[8] == b'-'
        && bytes[11] == b' '
        && bytes[14] == b':'
        && bytes[17] == b':'
        && bytes[1..5].iter().all(u8::is_ascii_digit)
        && bytes[6..8].iter().all(u8::is_ascii_digit)
        && bytes[9..11].iter().all(u8::is_ascii_digit)
        && bytes[12..14].iter().all(u8::is_ascii_digit)
        && bytes[15..17].iter().all(u8::is_ascii_digit)
        && bytes[18..20].iter().all(u8::is_ascii_digit)
}

/// Validates that `data` is either pure ASCII or valid UTF-8 with no NUL bytes.
fn detect_encoding(data: &[u8]) -> Result<StringEncoding> {
    if data.contains(&0) {
        return Err(err(
            data.iter().position(|&b| b == 0).unwrap_or(0),
            "unexpected NUL byte in UV text export",
        ));
    }
    if data.is_ascii() {
        return Ok(StringEncoding::Ascii);
    }
    if std::str::from_utf8(data).is_ok() {
        return Ok(StringEncoding::Utf8);
    }
    Err(err(0, "invalid UTF-8 encoding for UV export"))
}

/// Splits `data` into `(content_start, content_end, line_end_with_newline)` tuples covering `[0..data.len())`.
fn split_lines_exact(data: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        if let Some(rel_lf) = data[pos..].iter().position(|&b| b == b'\n') {
            let lf = pos + rel_lf;
            let content_end = if lf > pos && data[lf - 1] == b'\r' {
                lf - 1
            } else {
                lf
            };
            out.push((pos, content_end, lf + 1));
            pos = lf + 1;
        } else {
            out.push((pos, data.len(), data.len()));
            pos = data.len();
        }
    }
    out
}

/// Splits a line slice `data[start..end]` on `sep`, returning `(cell_start, cell_end)` byte offsets.
fn split_cells(data: &[u8], start: usize, end: usize, sep: u8) -> Vec<(usize, usize)> {
    let mut cells = Vec::new();
    let mut cstart = start;
    for (rel, &b) in data[start..end].iter().enumerate() {
        if b == sep {
            cells.push((cstart, start + rel));
            cstart = start + rel + 1;
        }
    }
    cells.push((cstart, end));
    cells
}

fn push_span(spans: &mut Vec<ByteSpan>, start: usize, end: usize, kind: FieldKind) {
    if start < end {
        spans.push(ByteSpan { start, end, kind });
    }
}

fn push_string(
    spans: &mut Vec<ByteSpan>,
    strings: &mut Vec<StringField>,
    start: usize,
    end: usize,
    encoding: StringEncoding,
    role: StringRole,
) {
    if start < end {
        spans.push(ByteSpan {
            start,
            end,
            kind: FieldKind::String(encoding, role),
        });
        strings.push(StringField {
            start,
            end,
            encoding,
            role,
        });
    }
}

fn is_sca_header_line(line: &[u8]) -> bool {
    const SCA_UTF8: &[u8] = "  序 号\t点号\t  数 值 \t  波 长\t峰谷类型\t".as_bytes();
    const SCA_BLANK: &[u8] = b" \t \t \t \t \t";
    line == SCA_UTF8 || line == SCA_BLANK
}

fn is_xls_header_line(line: &[u8]) -> bool {
    const XLS_UTF8: &[u8] =
        "  序 号\t  样品编号\t  数 值 \t  波 长\t  类 型\t  时    间\t".as_bytes();
    line == XLS_UTF8
}

/// Parses a UV text export (`.all`, `.sca`, `.xls`, or `.txt`) completely from byte 0 to EOF,
/// assigning every byte to a typed [`ByteSpan`].
pub fn parse_document(kind: UvTextKind, data: &[u8]) -> Result<ParsedUvText> {
    if data.is_empty() {
        return Err(err(0, "empty UV text export"));
    }
    let encoding = detect_encoding(data)?;
    if kind == UvTextKind::All && encoding != StringEncoding::Ascii {
        return Err(err(0, "UV .all export must be pure ASCII"));
    }

    let lines = split_lines_exact(data);
    let mut spans = Vec::new();
    let mut strings = Vec::new();
    let row_count = match kind {
        UvTextKind::All => parse_all(data, &lines, &mut spans, &mut strings)?,
        UvTextKind::Sca => parse_sca(data, &lines, encoding, &mut spans, &mut strings)?,
        UvTextKind::Xls => parse_xls(data, &lines, encoding, &mut spans, &mut strings)?,
        UvTextKind::Txt => parse_txt(data, &lines, encoding, &mut spans, &mut strings)?,
    };

    let doc = ParsedUvText {
        kind,
        encoding,
        doc_len: data.len(),
        row_count,
        spans,
        strings,
    };
    doc.verify_full_coverage()?;
    Ok(doc)
}

fn parse_all(
    data: &[u8],
    lines: &[(usize, usize, usize)],
    spans: &mut Vec<ByteSpan>,
    strings: &mut Vec<StringField>,
) -> Result<usize> {
    let &(hstart, hend, hnext) = lines.first().ok_or_else(|| err(0, "missing .all header"))?;
    let hcells = split_cells(data, hstart, hend, b'\t');
    let trailing_tab = hcells.last().is_some_and(|&(a, z)| a == z);
    let active_cols = if trailing_tab {
        hcells.len().saturating_sub(1)
    } else {
        hcells.len()
    };
    if active_cols < 3 {
        return Err(err(hstart, "UV .all header must have at least 3 columns"));
    }
    if &data[hcells[0].0..hcells[0].1] != b"No." || &data[hcells[1].0..hcells[1].1] != b"WL(nm)" {
        return Err(err(hstart, "unexpected UV .all header columns"));
    }
    for (ci, &(a, z)) in hcells.iter().enumerate() {
        if ci > 0 {
            push_span(spans, a - 1, a, FieldKind::Fixed);
        }
        if trailing_tab && ci == active_cols {
            continue;
        }
        if ci < 2 {
            push_string(
                spans,
                strings,
                a,
                z,
                StringEncoding::Ascii,
                StringRole::ColumnHeader,
            );
        } else {
            let expected = (ci - 1).to_string();
            if &data[a..z] != expected.as_bytes() {
                return Err(err(
                    a,
                    format!("unexpected UV .all scan column header (expected {expected})"),
                ));
            }
            push_span(spans, a, z, FieldKind::Number);
        }
    }
    push_span(spans, hend, hnext, FieldKind::Fixed);

    let mut rows = 0usize;
    for &(lstart, lend, lnext) in &lines[1..] {
        if lstart == lend {
            push_span(spans, lend, lnext, FieldKind::Fixed);
            continue;
        }
        let cells = split_cells(data, lstart, lend, b'\t');
        if cells.len() != hcells.len() {
            return Err(err(
                lstart,
                format!(
                    "UV .all row has {} tab cells (expected {})",
                    cells.len(),
                    hcells.len()
                ),
            ));
        }
        for (ci, &(a, z)) in cells.iter().enumerate() {
            if ci > 0 {
                push_span(spans, a - 1, a, FieldKind::Fixed);
            }
            let cell = &data[a..z];
            if trailing_tab && ci == active_cols {
                if !cell.is_empty() {
                    return Err(err(a, "unexpected trailing column value in UV .all"));
                }
                continue;
            }
            if ci == 0 {
                if cell.iter().all(|&b| b == b' ') {
                    push_span(spans, a, z, FieldKind::Fixed);
                } else if is_ascii_int(cell) {
                    push_span(spans, a, z, FieldKind::Number);
                } else {
                    return Err(err(a, "invalid row index in UV .all"));
                }
            } else if ci == 1 {
                if cell.iter().all(|&b| b == b' ') {
                    push_span(spans, a, z, FieldKind::Fixed);
                } else if is_ascii_float(cell) {
                    push_span(spans, a, z, FieldKind::Number);
                } else {
                    return Err(err(a, "invalid wavelength in UV .all"));
                }
            } else if cell.iter().all(|&b| b == b' ') {
                push_span(spans, a, z, FieldKind::Fixed);
            } else if is_ascii_float(cell) {
                push_span(spans, a, z, FieldKind::Number);
            } else {
                return Err(err(a, "invalid absorbance value in UV .all"));
            }
        }
        push_span(spans, lend, lnext, FieldKind::Fixed);
        rows += 1;
    }

    if rows == 0 {
        return Err(err(hnext, "UV .all export has no data rows"));
    }
    Ok(rows)
}

fn parse_sca(
    data: &[u8],
    lines: &[(usize, usize, usize)],
    encoding: StringEncoding,
    spans: &mut Vec<ByteSpan>,
    strings: &mut Vec<StringField>,
) -> Result<usize> {
    let &(hstart, hend, hnext) = lines.first().ok_or_else(|| err(0, "missing .sca header"))?;
    if !is_sca_header_line(&data[hstart..hend]) {
        return Err(err(hstart, "unexpected UV .sca header line"));
    }
    let hcells = split_cells(data, hstart, hend, b'\t');
    for (ci, &(a, z)) in hcells.iter().enumerate() {
        if ci > 0 {
            push_span(spans, a - 1, a, FieldKind::Fixed);
        }
        if a < z {
            if data[a..z].iter().all(|&b| b == b' ') {
                push_span(spans, a, z, FieldKind::Fixed);
            } else {
                push_string(spans, strings, a, z, encoding, StringRole::ColumnHeader);
            }
        }
    }
    push_span(spans, hend, hnext, FieldKind::Fixed);

    let mut rows = 0usize;
    for &(lstart, lend, lnext) in &lines[1..] {
        let cells = split_cells(data, lstart, lend, b'\t');
        if cells.len() != 6 || cells[5].0 != cells[5].1 {
            return Err(err(
                lstart,
                format!(
                    "UV .sca row must have 5 tab-terminated columns (found {})",
                    cells.len()
                ),
            ));
        }
        let all_blank = cells[..5]
            .iter()
            .all(|&(a, z)| data[a..z].iter().all(|&b| b == b' '));
        for (ci, &(a, z)) in cells.iter().enumerate() {
            if ci > 0 {
                push_span(spans, a - 1, a, FieldKind::Fixed);
            }
            if ci == 5 {
                continue;
            }
            let cell = &data[a..z];
            if all_blank {
                push_span(spans, a, z, FieldKind::Fixed);
                continue;
            }
            match ci {
                0 => {
                    if !is_ascii_int(cell) {
                        return Err(err(a, "invalid row index in UV .sca"));
                    }
                    push_span(spans, a, z, FieldKind::Number);
                }
                1 => {
                    if cell == b"_" {
                        push_string(
                            spans,
                            strings,
                            a,
                            z,
                            StringEncoding::Ascii,
                            StringRole::Keyword,
                        );
                    } else if is_ascii_int(cell) {
                        push_span(spans, a, z, FieldKind::Number);
                    } else {
                        return Err(err(a, "invalid point index in UV .sca"));
                    }
                }
                2 | 3 => {
                    if !is_ascii_float(cell) {
                        return Err(err(a, "invalid numeric value in UV .sca"));
                    }
                    push_span(spans, a, z, FieldKind::Number);
                }
                4 => {
                    if cell.iter().all(|&b| b == b' ') {
                        push_span(spans, a, z, FieldKind::Fixed);
                    } else if matches!(cell, b"Apex" | b"Vale" | b"Label") {
                        push_string(
                            spans,
                            strings,
                            a,
                            z,
                            StringEncoding::Ascii,
                            StringRole::Keyword,
                        );
                    } else {
                        return Err(err(a, "unknown peak/valley type in UV .sca"));
                    }
                }
                _ => unreachable!(),
            }
        }
        push_span(spans, lend, lnext, FieldKind::Fixed);
        rows += 1;
    }
    Ok(rows)
}

fn parse_xls(
    data: &[u8],
    lines: &[(usize, usize, usize)],
    encoding: StringEncoding,
    spans: &mut Vec<ByteSpan>,
    strings: &mut Vec<StringField>,
) -> Result<usize> {
    let &(hstart, hend, hnext) = lines.first().ok_or_else(|| err(0, "missing .xls header"))?;
    if !is_xls_header_line(&data[hstart..hend]) {
        return Err(err(hstart, "unexpected UV .xls header line"));
    }
    let hcells = split_cells(data, hstart, hend, b'\t');
    for (ci, &(a, z)) in hcells.iter().enumerate() {
        if ci > 0 {
            push_span(spans, a - 1, a, FieldKind::Fixed);
        }
        if a < z {
            push_string(spans, strings, a, z, encoding, StringRole::ColumnHeader);
        }
    }
    push_span(spans, hend, hnext, FieldKind::Fixed);

    let mut rows = 0usize;
    for &(lstart, lend, lnext) in &lines[1..] {
        let cells = split_cells(data, lstart, lend, b'\t');
        if cells.len() != 7 || cells[6].0 != cells[6].1 {
            return Err(err(
                lstart,
                format!(
                    "UV .xls row must have 6 tab-terminated columns (found {})",
                    cells.len()
                ),
            ));
        }
        for (ci, &(a, z)) in cells.iter().enumerate() {
            if ci > 0 {
                push_span(spans, a - 1, a, FieldKind::Fixed);
            }
            if ci == 6 {
                continue;
            }
            let cell = &data[a..z];
            match ci {
                0 => {
                    if !is_ascii_int(cell) {
                        return Err(err(a, "invalid row index in UV .xls"));
                    }
                    push_span(spans, a, z, FieldKind::Number);
                }
                1 => {
                    if cell.iter().all(|&b| b == b' ') {
                        push_span(spans, a, z, FieldKind::Fixed);
                    } else {
                        push_string(spans, strings, a, z, encoding, StringRole::SampleName);
                    }
                }
                2 | 3 => {
                    if !is_ascii_float(cell) {
                        return Err(err(a, "invalid numeric value in UV .xls"));
                    }
                    push_span(spans, a, z, FieldKind::Number);
                }
                4 => {
                    if !matches!(cell, b"A" | b"T" | b"E") {
                        return Err(err(a, "unknown measurement mode in UV .xls"));
                    }
                    push_string(
                        spans,
                        strings,
                        a,
                        z,
                        StringEncoding::Ascii,
                        StringRole::Keyword,
                    );
                }
                5 => {
                    if !is_clock_time(cell) {
                        return Err(err(a, "invalid clock time in UV .xls"));
                    }
                    push_string(
                        spans,
                        strings,
                        a,
                        z,
                        StringEncoding::Ascii,
                        StringRole::Timestamp,
                    );
                }
                _ => unreachable!(),
            }
        }
        push_span(spans, lend, lnext, FieldKind::Fixed);
        rows += 1;
    }
    if rows == 0 {
        return Err(err(hnext, "UV .xls export has no data rows"));
    }
    Ok(rows)
}

fn parse_txt(
    data: &[u8],
    lines: &[(usize, usize, usize)],
    encoding: StringEncoding,
    spans: &mut Vec<ByteSpan>,
    strings: &mut Vec<StringField>,
) -> Result<usize> {
    if lines.len() < 4 {
        return Err(err(
            0,
            "UV .txt export must have 3 header lines and data rows",
        ));
    }

    let (l0s, l0e, l0n) = lines[0];
    let c0 = split_cells(data, l0s, l0e, b',');
    if c0.len() != 2 || &data[c0[0].0..c0[0].1] != b"SPECTRUM" {
        return Err(err(l0s, "UV .txt line 0 must start with SPECTRUM,<mode>"));
    }
    let mode = &data[c0[1].0..c0[1].1];
    if !matches!(mode, b"A" | b"T" | b"E" | b"C") {
        return Err(err(c0[1].0, "invalid spectrum mode in UV .txt line 0"));
    }
    push_string(
        spans,
        strings,
        c0[0].0,
        c0[0].1,
        StringEncoding::Ascii,
        StringRole::Keyword,
    );
    push_span(spans, c0[1].0 - 1, c0[1].0, FieldKind::Fixed);
    push_string(
        spans,
        strings,
        c0[1].0,
        c0[1].1,
        StringEncoding::Ascii,
        StringRole::Keyword,
    );
    push_span(spans, l0e, l0n, FieldKind::Fixed);

    let (l1s, l1e, l1n) = lines[1];
    let comma = data[l1s..l1e]
        .iter()
        .position(|&b| b == b',')
        .map(|r| l1s + r)
        .ok_or_else(|| err(l1s, "UV .txt line 1 missing comma"))?;
    let npts_bytes = &data[l1s..comma];
    let expected_npts: usize = std::str::from_utf8(npts_bytes)
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| err(l1s, "invalid point count in UV .txt line 1"))?;
    push_span(spans, l1s, comma, FieldKind::Number);
    push_span(spans, comma, comma + 1, FieldKind::Fixed);
    let mut name_start = comma + 1;
    while name_start < l1e && matches!(data[name_start], b' ' | b'\t') {
        name_start += 1;
    }
    push_span(spans, comma + 1, name_start, FieldKind::Fixed);
    if name_start < l1e {
        push_string(
            spans,
            strings,
            name_start,
            l1e,
            encoding,
            StringRole::SampleName,
        );
    }
    push_span(spans, l1e, l1n, FieldKind::Fixed);

    let (l2s, l2e, l2n) = lines[2];
    let c2 = split_cells(data, l2s, l2e, b',');
    if c2.len() != 5 {
        return Err(err(
            l2s,
            "UV .txt line 2 must have 5 comma-separated fields",
        ));
    }
    for (ci, &(a, z)) in c2.iter().enumerate() {
        if ci > 0 {
            push_span(spans, a - 1, a, FieldKind::Fixed);
        }
        if ci < 4 {
            if !is_ascii_float(&data[a..z]) {
                return Err(err(a, "non-numeric header parameter in UV .txt line 2"));
            }
            push_span(spans, a, z, FieldKind::Number);
        } else {
            if !is_hash_timestamp(&data[a..z]) {
                return Err(err(a, "invalid timestamp in UV .txt line 2"));
            }
            push_string(
                spans,
                strings,
                a,
                z,
                StringEncoding::Ascii,
                StringRole::Timestamp,
            );
        }
    }
    push_span(spans, l2e, l2n, FieldKind::Fixed);

    let mut point_count = 0usize;
    for &(ls, le, ln) in &lines[3..] {
        if ls == le {
            push_span(spans, le, ln, FieldKind::Fixed);
            continue;
        }
        let cells = split_cells(data, ls, le, b',');
        for (ci, &(a, z)) in cells.iter().enumerate() {
            if ci > 0 {
                push_span(spans, a - 1, a, FieldKind::Fixed);
            }
            if !is_ascii_float(&data[a..z]) {
                return Err(err(a, "invalid float value in UV .txt data row"));
            }
            push_span(spans, a, z, FieldKind::Number);
            point_count += 1;
        }
        push_span(spans, le, ln, FieldKind::Fixed);
    }

    if point_count != expected_npts {
        return Err(err(
            lines[1].0,
            format!("UV .txt declared {expected_npts} points but contained {point_count}"),
        ));
    }
    Ok(point_count)
}

/// Parses a plain-text UV-Vis export into a [`UvTextTable`].
pub fn parse_uvtext(data: &[u8]) -> Result<UvTextTable> {
    let text = decode_text_auto(data);
    let mut rows: Vec<(f64, Vec<f64>)> = Vec::new();
    let mut expected_cols: Option<usize> = None;

    for line in text.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<f64> = trimmed
            .split_ascii_whitespace()
            .map(|tok| tok.parse::<f64>())
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|err| InstrumentError::InvalidUvText(format!("invalid numeric row: {err}")))?;
        if cols.iter().any(|v| !v.is_finite()) {
            return Err(InstrumentError::InvalidUvText(
                "non-finite value in UV text export".to_owned(),
            ));
        }
        if cols.len() < 3 {
            return Err(InstrumentError::InvalidUvText(
                "UV text row must have at least 3 columns".to_owned(),
            ));
        }
        let scan_cols = cols.len() - 2;
        if let Some(prev) = expected_cols {
            if prev != scan_cols {
                return Err(InstrumentError::InvalidUvText(
                    "inconsistent column count in UV text export".to_owned(),
                ));
            }
        } else {
            expected_cols = Some(scan_cols);
        }
        rows.push((cols[1], cols[2..].to_vec()));
    }

    if rows.is_empty() {
        return Err(InstrumentError::InvalidUvText(
            "UV text export contains no data rows".to_owned(),
        ));
    }

    rows.sort_by(|a, b| a.0.total_cmp(&b.0));

    let num_scans = expected_cols.unwrap_or(0);
    let mut wavelengths = Vec::with_capacity(rows.len());
    let mut scans = vec![Vec::with_capacity(rows.len()); num_scans];
    for (wl, vals) in rows {
        wavelengths.push(wl);
        for (col, val) in vals.into_iter().enumerate() {
            scans[col].push(val);
        }
    }

    Ok(UvTextTable { wavelengths, scans })
}

/// Parses a plain-text UV-Vis export into a unified [`InstrumentReading`].
pub fn read_uvtext(data: &[u8]) -> Result<InstrumentReading> {
    let table = parse_uvtext(data)?;
    let traces = table
        .scans
        .into_iter()
        .enumerate()
        .map(|(i, col)| Trace {
            label: format!("UV scan {}", i + 1),
            x_unit: "nm".to_owned(),
            y_unit: "AU".to_owned(),
            points: table.wavelengths.iter().copied().zip(col).collect(),
        })
        .collect();

    Ok(InstrumentReading {
        technique: Technique::Uv,
        vendor_format: VendorFormat::UvText,
        traces,
        ..InstrumentReading::default()
    })
}

/// Parses the strictly ASCII mode and acquisition timestamp from a UV `.txt` spectrum export.
pub fn parse_txt_header(data: &[u8]) -> Result<UvTextHeader> {
    let text = Encoding::detect(data).decode(data);
    let bytes = text.as_bytes();
    parse_document(UvTextKind::Txt, bytes)?;
    let lines = split_lines_exact(bytes);
    let c0 = split_cells(bytes, lines[0].0, lines[0].1, b',');
    let c2 = split_cells(bytes, lines[2].0, lines[2].1, b',');
    let mode = text[c0[1].0..c0[1].1].to_owned();
    let ts_raw = &text[c2[4].0..c2[4].1];
    let acquired_at = ts_raw
        .strip_prefix('#')
        .and_then(|s| s.strip_suffix('#'))
        .unwrap_or(ts_raw)
        .to_owned();
    Ok(UvTextHeader { mode, acquired_at })
}

/// Extracts `Apex` peak rows from a UV `.sca` peak/valley summary table (GBK or UTF-8).
pub fn parse_sca_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<UvPeak>> {
    let text = Encoding::detect(data).decode(data);
    let bytes = text.as_bytes();
    parse_document(UvTextKind::Sca, bytes)?;
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let lines = split_lines_exact(bytes);
    let mut peaks = Vec::new();
    for &(lstart, lend, _) in &lines[1..] {
        let cells = split_cells(bytes, lstart, lend, b'\t');
        if cells.len() < 5 || &bytes[cells[4].0..cells[4].1] != b"Apex" {
            continue;
        }
        let abs = text[cells[2].0..cells[2].1].parse::<f64>().ok();
        let nm = text[cells[3].0..cells[3].1].parse::<f64>().ok();
        if let (Some(nm), Some(absorbance)) = (nm, abs)
            && nm.is_finite()
            && nm > 0.0
            && absorbance.is_finite()
        {
            peaks.push(UvPeak { nm, absorbance });
        }
    }
    if peaks.len() > max_peaks {
        peaks.sort_by(|a, b| b.absorbance.total_cmp(&a.absorbance));
        peaks.truncate(max_peaks);
    }
    peaks.sort_by(|a, b| a.nm.total_cmp(&b.nm));
    Ok(peaks)
}

/// Extracts up to `max_peaks` prominent λ_max absorbance peaks from the first scan of a UV `.all` table.
pub fn extract_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<UvPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let table = parse_uvtext(data)?;
    let Some(scan) = table.scans.first() else {
        return Ok(Vec::new());
    };
    let indices = prominent_peaks(&table.wavelengths, scan, max_peaks, 5.0, 0.02);
    let mut peaks: Vec<UvPeak> = indices
        .into_iter()
        .map(|i| UvPeak {
            nm: table.wavelengths[i],
            absorbance: scan[i],
        })
        .collect();
    peaks.sort_by(|a, b| a.nm.total_cmp(&b.nm));
    Ok(peaks)
}
