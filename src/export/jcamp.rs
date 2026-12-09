use crate::document::Points;
use crate::export::id::ExportId;

pub const ORIGIN: &str = "Sequency Labs";
pub const OWNER: &str = "Sequency Labs";

const LINE_LIMIT: usize = 80;

#[must_use]
pub fn format_f64(v: f64) -> String {
    format!("{v}")
}

#[must_use]
pub fn format_f32(v: f32) -> String {
    format!("{v}")
}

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

pub(crate) fn scaled_first(points: &Points, i: usize, factor: f64) -> Option<f64> {
    Some(parse_number(&point_text(points, i))? * factor).filter(|v| v.is_finite())
}

pub(crate) fn point_text(points: &Points, i: usize) -> String {
    match points {
        Points::F32(v) => format_f32(v[i]),
        Points::F64(v) => format_f64(v[i]),
    }
}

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

    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        self.finite.then(|| self.out.into_bytes())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Allowed {
    Id,
    Empty,
    Number,
    Numbers,
    Const(&'static [&'static str]),
    Check(fn(&str) -> bool),
}

#[derive(Clone, Copy)]
pub(crate) struct Label {
    pub name: &'static str,
    pub value: Allowed,
    pub required: bool,
}

pub(crate) const fn required(name: &'static str, value: Allowed) -> Label {
    Label {
        name,
        value,
        required: true,
    }
}

pub(crate) const fn optional(name: &'static str, value: Allowed) -> Label {
    Label {
        name,
        value,
        required: false,
    }
}

pub(crate) struct Labels {
    pub list: &'static [Label],
    pub ordered: bool,
    pub pages: fn(&[usize]) -> Option<Pages>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pages {
    pub blocks: usize,
    pub points: usize,
}

pub(crate) const fn no_ntuples(_: &[usize]) -> Option<Pages> {
    None
}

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
