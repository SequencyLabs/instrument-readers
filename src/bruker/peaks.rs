use crate::binary::decode_text_auto;
use crate::types::{Peak, Trace, prominent_peaks};

const MAX_PEAKS: usize = 50;

/// Finds the most prominent peaks of a spectrum.
///
/// It returns at most `max_peaks` peaks. Each peak has [`x`](Peak::x) and a
/// [`height`](Peak::height) relative to the tallest peak, which is 1.
/// It returns no peaks when `x` and `y` have different lengths.
#[must_use]
pub fn pick_peaks(x: &[f64], y: &[f64], max_peaks: usize) -> Vec<Peak> {
    let (Some(&first), Some(&last)) = (x.first(), x.last()) else {
        return Vec::new();
    };
    if max_peaks == 0 || x.len() < 3 || x.len() != y.len() {
        return Vec::new();
    }
    let min_spacing = ((first - last).abs() * 0.0005).max(0.005);
    let peaks = prominent_peaks(x, y, max_peaks, min_spacing, 0.01)
        .into_iter()
        .map(|i| (x[i], y[i]))
        .filter(|&(at, height)| at.is_finite() && height.is_finite() && height > 0.0)
        .collect();
    normalize_and_cap(peaks, max_peaks)
}

pub(crate) fn picked(peaklist_xml: Option<&[u8]>, spectrum: Option<&Trace>) -> Vec<Peak> {
    match peaklist_xml.and_then(parse_peaklist_xml) {
        Some(peaks) if !peaks.is_empty() => normalize_and_cap(peaks, MAX_PEAKS),
        _ => spectrum.map_or_else(Vec::new, |trace| {
            let (x, y): (Vec<f64>, Vec<f64>) = trace.points.iter().copied().unzip();
            pick_peaks(&x, &y, MAX_PEAKS)
        }),
    }
}

fn parse_peaklist_xml(data: &[u8]) -> Option<Vec<(f64, f64)>> {
    let text = decode_text_auto(data);
    let doc = roxmltree::Document::parse(&text).ok()?;
    let number = |v: &str| v.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    Some(
        doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "Peak1D")
            .filter_map(|n| {
                Some((
                    n.attribute("F1")
                        .or_else(|| n.attribute("F1_ppm"))
                        .and_then(number)?,
                    n.attribute("intensity").and_then(number)?,
                ))
            })
            .collect(),
    )
}

pub(crate) fn integrals(intrng: &[u8], spectrum: &Trace) -> Vec<Peak> {
    let mut out: Vec<Peak> = integral_regions(intrng)
        .into_iter()
        .map(|(from, to)| Peak {
            area: Some(integral(&spectrum.points, to, from, 0.02)),
            start: Some(from),
            end: Some(to),
            ..Peak::default()
        })
        .filter(|p| p.area.is_some_and(f64::is_finite))
        .collect();
    let max_abs = out
        .iter()
        .filter_map(|p| p.area)
        .map(f64::abs)
        .fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for area in out.iter_mut().filter_map(|p| p.area.as_mut()) {
            *area /= max_abs;
        }
    }
    out
}

fn normalize_and_cap(mut peaks: Vec<(f64, f64)>, max_peaks: usize) -> Vec<Peak> {
    if peaks.len() > max_peaks {
        peaks.sort_by(|a, b| {
            b.1.abs()
                .total_cmp(&a.1.abs())
                .then_with(|| b.0.total_cmp(&a.0))
        });
        peaks.truncate(max_peaks);
    }
    let max_abs = peaks.iter().map(|p| p.1.abs()).fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for p in &mut peaks {
            p.1 /= max_abs;
        }
    }
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    peaks
        .into_iter()
        .map(|(x, height)| Peak {
            height: Some(height),
            x: Some(x),
            ..Peak::default()
        })
        .collect()
}

fn integral_regions(data: &[u8]) -> Vec<(f64, f64)> {
    let mut regions: Vec<(f64, f64)> = decode_text_auto(data)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let a = parts.next()?.parse::<f64>().ok()?;
            let b = parts.next()?.parse::<f64>().ok()?;
            (a.is_finite() && b.is_finite() && a != b).then(|| (a.max(b), a.min(b)))
        })
        .collect();
    regions.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    regions
}

fn integral(points: &[(f64, f64)], lo: f64, hi: f64, flank: f64) -> f64 {
    let mut flanks: Vec<f64> = points
        .iter()
        .filter(|&&(ppm, _)| ((lo - flank)..lo).contains(&ppm) || (ppm > hi && ppm <= hi + flank))
        .map(|&(_, y)| y)
        .collect();
    let baseline = median(&mut flanks).unwrap_or(0.0);
    points
        .iter()
        .filter(|&&(ppm, _)| (lo..=hi).contains(&ppm))
        .map(|&(_, y)| y - baseline)
        .sum()
}

fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    match values.len() {
        0 => None,
        n if n % 2 == 1 => Some(values[mid]),
        _ => Some((values[mid - 1] + values[mid]) / 2.0),
    }
}
