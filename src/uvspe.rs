use crate::binary::{fits_digits, is_ascii_digits};
use crate::document::Encoding;
use crate::error::{Error, Kind, Result};
use crate::span::MaskedField;
use crate::types::{InstrumentReading, Peak, Technique, Trace, VendorFormat};
use crate::uvtext::{self, UvPeak};

const MAX_PEAKS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UvSpeHeader {
    pub(crate) date: Option<String>,
    pub(crate) clock_time: Option<String>,
}

pub(crate) const HEADER_LEN: usize = 1050;
pub(crate) const RECORD_LEN: usize = 525;
pub(crate) const SLOT_LEN: usize = 21;

const HEADER_READ: [usize; 4] = [0, 6, 16, 17];
const RECORD_READ: [usize; 5] = [2, 3, 5, 16, 17];
const OPERATOR_SLOTS: [usize; 2] = [16, 17];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedSpe {
    pub record_count: usize,
    operators: Vec<MaskedField>,
}

fn err(at: usize, what: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::invalid(VendorFormat::UvSpe, Kind::malformed(what)).at(at)
}

fn is_blank(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == b' ')
}

fn is_iso_date(bytes: &[u8]) -> bool {
    fits_digits(bytes, b"9999-99-99")
}

fn is_slash_date(bytes: &[u8]) -> bool {
    let mut parts = bytes.split(|&b| b == b'/');
    let (Some(y), Some(m), Some(d), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    y.len() == 4
        && (1..=2).contains(&m.len())
        && (1..=2).contains(&d.len())
        && is_ascii_digits(y)
        && is_ascii_digits(m)
        && is_ascii_digits(d)
}

fn is_clock_time(bytes: &[u8]) -> bool {
    fits_digits(bytes.strip_suffix(b"*").unwrap_or(bytes), b"99:99:99:999")
}

fn operator(data: &[u8], off: usize, out: &mut Vec<MaskedField>) {
    let value_end = off + 1 + usize::from(data[off]);
    let mut start = off + 1;
    for run in data[start..off + SLOT_LEN].chunk_by(|a, b| (*a == 0) == (*b == 0)) {
        let end = start + run.len();
        for (a, b) in [(start, end.min(value_end)), (start.max(value_end), end)] {
            if a < b && data[a] != 0 && !is_blank(&data[a..b]) {
                out.push(MaskedField {
                    start: a,
                    end: b,
                    encoding: Encoding::Gbk,
                });
            }
        }
        start = end;
    }
}

pub(crate) fn fits(len: usize) -> bool {
    len >= HEADER_LEN && len.is_multiple_of(RECORD_LEN)
}

pub(crate) fn parse_document(data: &[u8]) -> Result<ParsedSpe> {
    if !fits(data.len()) {
        return Err(err(
            0,
            format!(
                "file of {} bytes is not a {HEADER_LEN}-byte header and {RECORD_LEN}-byte records",
                data.len()
            ),
        ));
    }
    let record_count = (data.len() - HEADER_LEN) / RECORD_LEN;
    let slots = HEADER_READ
        .iter()
        .map(|&s| (s, s * SLOT_LEN))
        .chain((0..record_count).flat_map(|r| {
            RECORD_READ
                .iter()
                .map(move |&s| (s, HEADER_LEN + r * RECORD_LEN + s * SLOT_LEN))
        }));
    let mut operators = Vec::new();
    for (slot, off) in slots {
        let len = usize::from(data[off]);
        if len >= SLOT_LEN {
            return Err(err(
                off,
                format!("slot at {off} gives Pascal length {len} >= {SLOT_LEN}"),
            ));
        }
        if OPERATOR_SLOTS.contains(&slot) {
            operator(data, off, &mut operators);
        }
    }
    Ok(ParsedSpe {
        record_count,
        operators,
    })
}

#[must_use]
pub(crate) fn select_fields_to_mask(doc: &ParsedSpe) -> Vec<MaskedField> {
    doc.operators.clone()
}

fn slot_bytes(data: &[u8], off: usize) -> &[u8] {
    let len = usize::from(data[off]);
    &data[off + 1..off + 1 + len]
}

fn normalize_header_date(bytes: &[u8]) -> Option<String> {
    if is_iso_date(bytes) {
        return std::str::from_utf8(bytes).ok().map(str::to_owned);
    }
    if is_slash_date(bytes) {
        let s = std::str::from_utf8(bytes).ok()?;
        let mut parts = s.split('/');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        return Some(format!("{y}-{m:0>2}-{d:0>2}"));
    }
    None
}

#[cfg(test)]
pub(crate) fn parse_header(data: &[u8]) -> Result<UvSpeHeader> {
    let doc = parse_document(data)?;
    Ok(header(data, &doc))
}

fn header(data: &[u8], doc: &ParsedSpe) -> UvSpeHeader {
    let date = normalize_header_date(slot_bytes(data, 0))
        .or_else(|| normalize_header_date(slot_bytes(data, 6 * SLOT_LEN)));
    let clock_time = (0..doc.record_count)
        .map(|rec_idx| slot_bytes(data, HEADER_LEN + rec_idx * RECORD_LEN + 5 * SLOT_LEN))
        .find(|val| is_clock_time(val))
        .and_then(|val| std::str::from_utf8(&val[..8]).ok())
        .map(str::to_owned);
    UvSpeHeader { date, clock_time }
}

fn scan(data: &[u8], doc: &ParsedSpe) -> Vec<(f64, f64)> {
    let number = |at| {
        std::str::from_utf8(slot_bytes(data, at))
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
    };
    let mut pairs: Vec<(f64, f64)> = (0..doc.record_count)
        .map(|rec_idx| HEADER_LEN + rec_idx * RECORD_LEN)
        .filter_map(|base| Some((number(base + 3 * SLOT_LEN)?, number(base + 2 * SLOT_LEN)?)))
        .filter(|&(nm, absorbance)| nm.is_finite() && nm > 0.0 && absorbance.is_finite())
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    pairs.dedup_by(|next, kept| {
        let same = (kept.0 - next.0).abs() < 1e-9;
        if same && next.1 > kept.1 {
            kept.1 = next.1;
        }
        same
    });
    pairs
}

pub(crate) fn read(data: &[u8]) -> Result<InstrumentReading> {
    let doc = parse_document(data)?;
    let UvSpeHeader { date, clock_time } = header(data, &doc);
    let points = scan(data, &doc);
    Ok(InstrumentReading {
        technique: Technique::Uv,
        vendor_format: VendorFormat::UvSpe,
        acquired_at: date.map(|date| match clock_time {
            Some(clock) => format!("{date}T{clock}"),
            None => date,
        }),
        peaks: peaks(&points, MAX_PEAKS)
            .into_iter()
            .map(Peak::from)
            .collect(),
        traces: (!points.is_empty())
            .then(|| Trace {
                label: "UV scan".to_owned(),
                x_unit: "nm".to_owned(),
                y_unit: "AU".to_owned(),
                points,
                ..Trace::default()
            })
            .into_iter()
            .collect(),
        ..InstrumentReading::default()
    })
}

#[cfg(test)]
pub(crate) fn extract_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<UvPeak>> {
    let doc = parse_document(data)?;
    Ok(peaks(&scan(data, &doc), max_peaks))
}

fn peaks(points: &[(f64, f64)], max_peaks: usize) -> Vec<UvPeak> {
    if points.len() < 3 {
        return points
            .iter()
            .take(max_peaks)
            .map(|&(nm, absorbance)| UvPeak { nm, absorbance })
            .collect();
    }
    let (nm, absorbance): (Vec<f64>, Vec<f64>) = points.iter().copied().unzip();
    uvtext::prominent(&nm, &absorbance, max_peaks)
}
