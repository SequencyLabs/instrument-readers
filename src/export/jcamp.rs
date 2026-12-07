//! What the JCAMP-DX writers share: how a number prints and parses, how a label and a data block are written, and the
//! one self-check every written file passes before it is returned.
//!
//! Every number prints as a positional decimal, never in exponent form: `0.0000001`, not `1e-7`. JCAMP-DX readers
//! tokenize data lines by character, and some read `e` as a compressed digit: the Python `jcamp` 1.2.2 reader reads
//! `1e-7` as three values, `1`, `-5` and `-7`. An `f64` prints in its shortest round-trip form ([`format_f64`]) and
//! an `f32` in its own ([`format_f32`]), so parsing the text as the same type gives back the stored bits. A value very
//! large or very small prints long: `5e-324` takes 326 characters, and has a data line to itself, past the 80-character
//! line limit.

use crate::document::Points;
use crate::export::id::ExportId;

/// `##ORIGIN` of every file the JCAMP-DX writers write.
pub const ORIGIN: &str = "Sequency Labs";
/// `##OWNER` of every file the JCAMP-DX writers write.
pub const OWNER: &str = "Sequency Labs";

const LINE_LIMIT: usize = 80;

/// Formats a finite `f64` as a positional decimal that parses back to the same bits, sign of zero included: an
/// integer as an integer, such as `4000`, and any other value in its shortest round-trip form, such as
/// `400.1324709` or `0.0000001`.
#[must_use]
pub fn format_f64(v: f64) -> String {
    format!("{v}")
}

/// Formats a finite `f32` as a positional decimal that parses as an `f32` back to the same bits: its shortest
/// round-trip form as an `f32`, such as `0.1` or `0.0000001`, not the longer form of the same value widened to `f64`.
#[must_use]
pub fn format_f32(v: f32) -> String {
    format!("{v}")
}

/// Parses a number the writers print: an optional `-`, digits, and an optional `.` followed by digits. Refuses an
/// exponent, a `+` and any other character, and a value that is not finite.
#[must_use]
pub fn parse_number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match digits.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (digits, None),
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(whole) || fraction.is_some_and(|f| !all_digits(f)) {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Point `i` of `points` as a reader gets it: its printed form parsed back, scaled by `factor`, as a writer gives a
/// `##FIRST` or `##LAST`. `None` when the result is not finite.
pub(crate) fn scaled_first(points: &Points, i: usize, factor: f64) -> Option<f64> {
    Some(parse_number(&point_text(points, i))? * factor).filter(|v| v.is_finite())
}

/// Point `i` of `points` in its stored type's shortest positional form.
pub(crate) fn point_text(points: &Points, i: usize) -> String {
    match points {
        Points::F32(v) => format_f32(v[i]),
        Points::F64(v) => format_f64(v[i]),
    }
}

/// Builds a file's text, label by label. A non-finite number marks the file unwritable instead of being printed.
pub(crate) struct Writer {
    out: String,
    finite: bool,
}

impl Writer {
    pub(crate) const fn new() -> Self {
        Self {
            out: String::new(),
            finite: true,
        }
    }

    pub(crate) fn label(&mut self, label: &str, value: &str) {
        self.out.push_str("##");
        self.out.push_str(label);
        self.out.push('=');
        if !value.is_empty() {
            self.out.push(' ');
            self.out.push_str(value);
        }
        self.out.push('\n');
    }

    pub(crate) fn number(&mut self, label: &str, v: f64) {
        self.numbers(label, &[v]);
    }

    pub(crate) fn numbers(&mut self, label: &str, values: &[f64]) {
        if values.iter().any(|v| !v.is_finite()) {
            self.finite = false;
            return;
        }
        let text: Vec<String> = values.iter().map(|&v| format_f64(v)).collect();
        self.label(label, &text.join(", "));
    }

    /// Writes `n` values as `(X++(Y..Y))` data lines: each line the x value of its first point, then as many values as
    /// fit in the line limit, at least one.
    pub(crate) fn data(&mut self, n: usize, x: impl Fn(usize) -> f64, y: impl Fn(usize) -> String) {
        let mut i = 0;
        while i < n {
            let xv = x(i);
            if !xv.is_finite() {
                self.finite = false;
                return;
            }
            let mut line = format_f64(xv);
            let start = i;
            while i < n {
                let v = y(i);
                if i > start && line.len() + 1 + v.len() > LINE_LIMIT {
                    break;
                }
                line.push(' ');
                line.push_str(&v);
                i += 1;
            }
            self.out.push_str(&line);
            self.out.push('\n');
        }
    }

    /// The file's bytes, or `None` when a number was not finite.
    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        self.finite.then(|| self.out.into_bytes())
    }
}

/// What a label's value may be.
#[derive(Clone, Copy)]
pub(crate) enum Allowed {
    /// The file's [`ExportId`].
    Id,
    Empty,
    /// One number, as [`parse_number`] reads it.
    Number,
    /// Numbers separated by `, `.
    Numbers,
    Const(&'static [&'static str]),
    /// A value this check accepts, such as a closed-table entry or a date.
    Check(fn(&str) -> bool),
}

/// A label a writer writes, what its value may be, and whether every file must hold it.
#[derive(Clone, Copy)]
pub(crate) struct Label {
    pub name: &'static str,
    pub value: Allowed,
    pub required: bool,
}

/// A label every file holds.
pub(crate) const fn required(name: &'static str, value: Allowed) -> Label {
    Label {
        name,
        value,
        required: true,
    }
}

/// A label a file may leave out.
pub(crate) const fn optional(name: &'static str, value: Allowed) -> Label {
    Label {
        name,
        value,
        required: false,
    }
}

/// The labels a writer writes. When `ordered`, each label appears at most once and in the list's order; otherwise a
/// label may appear anywhere and repeat.
pub(crate) struct Labels {
    pub list: &'static [Label],
    pub ordered: bool,
    /// The data blocks an NTUPLES file holds, and the points each holds, from its `##VAR_DIM`. `None` refuses the
    /// `##VAR_DIM`.
    pub pages: fn(&[usize]) -> Option<Pages>,
}

/// How many data blocks an NTUPLES file holds, and how many points each holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pages {
    pub blocks: usize,
    pub points: usize,
}

/// The pages rule of a writer that writes no `##VAR_DIM`.
pub(crate) const fn no_ntuples(_: &[usize]) -> Option<Pages> {
    None
}

/// Parses a written file again and accepts it only when:
/// - it is printable ASCII lines that end in `\n`, with no `$$` comment;
/// - its first line is `##TITLE=` with the file's ID, and its last is `##END=`;
/// - every label is in `labels`, with a value of the kind the label allows, in the list's order when it is ordered,
///   and every required label is present;
/// - every other line is a data line after `##XYDATA=` or `##DATA TABLE=`, of positional numbers alone, an x value
///   then y values;
/// - each data block holds as many y values as the `##NPOINTS=` before it;
/// - a file with a `##VAR_DIM=` holds as many data blocks, each of as many points, as `labels.pages` reads from it,
///   and a file without one holds a single data block.
///
/// The reason it refuses is this module's own text and names no value from the file.
pub(crate) fn self_check(bytes: &[u8], id: &ExportId, labels: &Labels) -> Result<(), &'static str> {
    if !bytes
        .iter()
        .all(|&b| b == b'\n' || (b' '..=b'~').contains(&b))
    {
        return Err("a byte is not printable ASCII");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8")?;
    if text.contains("$$") {
        return Err("a $$ comment");
    }
    let body = text
        .strip_suffix('\n')
        .ok_or("the file does not end in a newline")?;
    let mut seen = vec![false; labels.list.len()];
    let mut last_index: Option<usize> = None;
    let mut npoints: Option<usize> = None;
    let mut in_data = false;
    let mut counted = 0usize;
    let mut seen_end = false;
    let mut first = true;
    let mut pages: Option<Pages> = None;
    let mut blocks = 0usize;
    for line in body.split('\n') {
        if seen_end {
            return Err("a line after ##END=");
        }
        if let Some(rest) = line.strip_prefix("##") {
            if in_data && Some(counted) != npoints {
                return Err("a data block's count differs from NPOINTS");
            }
            in_data = false;
            counted = 0;
            let (label, value) = rest.split_once('=').ok_or("a label without '='")?;
            let value = value.strip_prefix(' ').unwrap_or(value);
            let index = labels
                .list
                .iter()
                .position(|l| l.name == label)
                .ok_or("a label this writer does not write")?;
            if first != (label == "TITLE") {
                return Err("##TITLE is not the first label alone");
            }
            first = false;
            if labels.ordered {
                if last_index.is_some_and(|last| index <= last) {
                    return Err("a label out of this writer's order, or repeated");
                }
                last_index = Some(index);
            }
            seen[index] = true;
            let ok = match labels.list[index].value {
                Allowed::Id => value == id.as_str(),
                Allowed::Empty => value.is_empty(),
                Allowed::Number => parse_number(value).is_some(),
                Allowed::Numbers => value.split(", ").all(|v| parse_number(v).is_some()),
                Allowed::Const(set) => set.contains(&value),
                Allowed::Check(check) => check(value),
            };
            if !ok {
                return Err("a label value that is not a number, constant or the ID");
            }
            match label {
                "NPOINTS" => {
                    npoints = parse_number(value)
                        .filter(|v| *v >= 1.0 && v.fract() == 0.0)
                        .map(|v| v as usize);
                }
                "VAR_DIM" => {
                    let dims: Option<Vec<usize>> = value
                        .split(", ")
                        .map(|v| {
                            parse_number(v)
                                .filter(|v| *v >= 1.0 && v.fract() == 0.0)
                                .map(|v| v as usize)
                        })
                        .collect();
                    if pages.is_some() {
                        return Err("a second ##VAR_DIM");
                    }
                    pages = Some(
                        dims.and_then(|d| (labels.pages)(&d))
                            .ok_or("a ##VAR_DIM this writer does not write")?,
                    );
                }
                "XYDATA" | "DATA TABLE" => {
                    in_data = true;
                    blocks += 1;
                    if pages.is_some_and(|p| npoints != Some(p.points)) {
                        return Err("a data block's NPOINTS differs from VAR_DIM");
                    }
                }
                "END" => seen_end = true,
                _ => {}
            }
        } else {
            if !in_data {
                return Err("a line outside a data block that is not a label");
            }
            let mut items = line.split(' ');
            if items.next().and_then(parse_number).is_none() {
                return Err("a data line without an x value");
            }
            for item in items {
                if parse_number(item).is_none() {
                    return Err("a data value that is not a number");
                }
                counted += 1;
            }
        }
    }
    if !seen_end {
        return Err("no ##END=");
    }
    if blocks != pages.map_or(1, |p| p.blocks) {
        return Err("the count of data blocks differs from VAR_DIM");
    }
    if labels
        .list
        .iter()
        .zip(&seen)
        .any(|(l, &s)| l.required && !s)
    {
        return Err("a label is missing");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_positionally_and_parse_back_to_the_same_bits() {
        for v in [
            0.0,
            -0.0,
            1.0e-7,
            -0.5,
            1.0e-300,
            5.0e-324,
            f64::MAX,
            9_007_199_254_740_993.0,
            1.0 / 3.0,
        ] {
            let text = format_f64(v);
            assert!(
                text.bytes()
                    .all(|b| b.is_ascii_digit() || b"-.".contains(&b)),
                "{text}"
            );
            assert_eq!(
                parse_number(&text).unwrap().to_bits(),
                v.to_bits(),
                "{text}"
            );
        }
        assert_eq!(format_f64(1.0e-7), "0.0000001");
        for v in [1.0e-7_f32, 0.1, -0.0, f32::MAX, f32::MIN_POSITIVE, 1.0e-45] {
            let text = format_f32(v);
            assert!(
                text.bytes()
                    .all(|b| b.is_ascii_digit() || b"-.".contains(&b)),
                "{text}"
            );
            assert_eq!(
                text.parse::<f32>().unwrap().to_bits(),
                v.to_bits(),
                "{text}"
            );
        }
        assert_eq!(format_f32(1.0e-7), "0.0000001");
        assert_eq!(format_f32(0.1), "0.1");
    }

    #[test]
    fn parse_number_refuses_an_exponent_and_anything_but_a_positional_decimal() {
        for bad in [
            "1e-7", "1E5", "+1", "1.", ".5", "-", "", "1.2.3", "0x10", "inf", "NaN", "1 2",
        ] {
            assert_eq!(parse_number(bad), None, "{bad}");
        }
        assert_eq!(
            parse_number("-0").map(f64::to_bits),
            Some((-0.0_f64).to_bits())
        );
    }
}
