use crate::binary::{decode_text_auto, fits_digits, is_ascii_float};
use crate::document::Encoding;
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Peak, Technique, Trace, VendorFormat, prominent_peaks};

const MAX_PEAKS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UvPeak {
    pub(crate) nm: f64,
    pub(crate) absorbance: f64,
}

impl From<UvPeak> for Peak {
    fn from(peak: UvPeak) -> Self {
        Self {
            x: Some(peak.nm),
            height: Some(peak.absorbance),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UvTextHeader {
    pub(crate) mode: UvMode,
    pub(crate) acquired_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UvMode {
    Absorbance,
    Transmittance,
    Energy,
    Concentration,
}

impl UvMode {
    const fn from_code(code: &[u8]) -> Option<Self> {
        Some(match code {
            b"A" => Self::Absorbance,
            b"T" => Self::Transmittance,
            b"E" => Self::Energy,
            b"C" => Self::Concentration,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UvTextTable {
    pub(crate) wavelengths: Vec<f64>,
    pub(crate) scans: Vec<Vec<f64>>,
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::UvText, kind)
}

fn err(at: usize, kind: Kind) -> Error {
    bad(kind).at(at)
}

fn decode(data: &[u8]) -> Result<String> {
    let text = Encoding::detect(data).decode(data).into_owned();
    if text.is_empty() {
        return Err(err(0, Kind::malformed("empty file")));
    }
    Ok(text)
}

fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |at, line| {
        let start = *at;
        *at += line.len();
        let content = line
            .strip_suffix('\n')
            .map_or(line, |l| l.strip_suffix('\r').unwrap_or(l));
        Some((start, content))
    })
}

fn cells(start: usize, line: &str, sep: char) -> Vec<(usize, &str)> {
    line.split(sep)
        .scan(start, |at, cell| {
            let cell_start = *at;
            *at += cell.len() + sep.len_utf8();
            Some((cell_start, cell))
        })
        .collect()
}

fn check(cell: (usize, &str), valid: bool, what: &'static str) -> Result<()> {
    if valid {
        Ok(())
    } else {
        Err(err(cell.0, Kind::malformed(what)))
    }
}

pub(crate) fn parse_table(data: &[u8]) -> Result<UvTextTable> {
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
            .map_err(|e| bad(Kind::malformed(format!("bad number: {e}"))))?;
        if cols.iter().any(|v| !v.is_finite()) {
            return Err(bad(Kind::malformed("non-finite value")));
        }
        if cols.len() < 3 {
            return Err(bad(Kind::malformed("row has fewer than 3 columns")));
        }
        let scan_cols = cols.len() - 2;
        if let Some(prev) = expected_cols {
            if prev != scan_cols {
                return Err(bad(Kind::malformed("rows differ in column count")));
            }
        } else {
            expected_cols = Some(scan_cols);
        }
        rows.push((cols[1], cols[2..].to_vec()));
    }

    if rows.is_empty() {
        return Err(bad(Kind::missing("data rows")));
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

fn reading(peaks: Vec<UvPeak>) -> InstrumentReading {
    InstrumentReading {
        technique: Technique::Uv,
        vendor_format: VendorFormat::UvText,
        peaks: peaks.into_iter().map(Peak::from).collect(),
        ..InstrumentReading::default()
    }
}

pub(crate) fn read_sca(data: &[u8]) -> Result<InstrumentReading> {
    parse_sca_peaks(data, MAX_PEAKS).map(reading)
}

pub(crate) fn read_txt(data: &[u8]) -> Result<InstrumentReading> {
    let header = parse_txt_header(data)?;
    Ok(InstrumentReading {
        acquired_at: Some(header.acquired_at.replacen(' ', "T", 1)),
        ..reading(Vec::new())
    })
}

pub(crate) fn read(data: &[u8]) -> Result<InstrumentReading> {
    let table = parse_table(data)?;
    let peaks = table
        .scans
        .first()
        .map(|scan| prominent(&table.wavelengths, scan, MAX_PEAKS))
        .unwrap_or_default();
    let traces = table
        .scans
        .into_iter()
        .enumerate()
        .map(|(i, col)| Trace {
            label: format!("UV scan {}", i + 1),
            x_unit: "nm".to_owned(),
            y_unit: "AU".to_owned(),
            points: table.wavelengths.iter().copied().zip(col).collect(),
            ..Trace::default()
        })
        .collect();

    Ok(InstrumentReading {
        traces,
        ..reading(peaks)
    })
}

pub(crate) fn parse_sca_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<UvPeak>> {
    let text = decode(data)?;
    let mut peaks = Vec::new();
    for (start, line) in lines(&text).skip(1) {
        let row = cells(start, line, '\t');
        let [_, _, value, nm, (_, kind), (_, "")] = row[..] else {
            return Err(err(
                start,
                Kind::malformed(format!(
                    ".sca row has {} tab cells, not 5 tab-terminated columns",
                    row.len()
                )),
            ));
        };
        if kind != "Apex" {
            continue;
        }
        check(value, is_ascii_float(value.1.as_bytes()), "bad .sca number")?;
        check(nm, is_ascii_float(nm.1.as_bytes()), "bad .sca number")?;
        if let (Ok(nm), Ok(absorbance)) = (nm.1.parse::<f64>(), value.1.parse::<f64>())
            && nm > 0.0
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

pub(crate) fn parse_txt_header(data: &[u8]) -> Result<UvTextHeader> {
    let text = decode(data)?;
    let lines: Vec<_> = lines(&text).collect();
    let [(l0, first), _, (l2, third), ..] = lines[..] else {
        return Err(err(
            0,
            Kind::malformed(".txt has fewer than 3 header lines"),
        ));
    };

    let [(_, "SPECTRUM"), (mode_at, mode)] = cells(l0, first, ',')[..] else {
        return Err(err(
            l0,
            Kind::malformed(".txt line 0 is not SPECTRUM,<mode>"),
        ));
    };
    let mode = UvMode::from_code(mode.as_bytes())
        .ok_or_else(|| err(mode_at, Kind::malformed("unknown .txt spectrum mode")))?;

    let [_, _, _, _, stamp] = cells(l2, third, ',')[..] else {
        return Err(err(
            l2,
            Kind::malformed(".txt line 2 does not have 5 comma-separated fields"),
        ));
    };
    check(
        stamp,
        fits_digits(stamp.1.as_bytes(), b"#9999-99-99 99:99:99#"),
        "bad .txt timestamp",
    )?;

    Ok(UvTextHeader {
        mode,
        acquired_at: stamp.1[1..stamp.1.len() - 1].to_owned(),
    })
}

#[cfg(test)]
pub(crate) fn extract_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<UvPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let table = parse_table(data)?;
    let Some(scan) = table.scans.first() else {
        return Ok(Vec::new());
    };
    Ok(prominent(&table.wavelengths, scan, max_peaks))
}

pub(crate) fn prominent(nm: &[f64], absorbance: &[f64], max_peaks: usize) -> Vec<UvPeak> {
    let mut peaks: Vec<UvPeak> = prominent_peaks(nm, absorbance, max_peaks, 5.0, 0.02)
        .into_iter()
        .map(|i| UvPeak {
            nm: nm[i],
            absorbance: absorbance[i],
        })
        .collect();
    peaks.sort_by(|a, b| a.nm.total_cmp(&b.nm));
    peaks
}
