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

#[cfg(test)]
mod tests {
    use super::*;

    const PROCS: &[u8] = b"##TITLE= Parameter file\n\
##$BYTORDP= 0\n\
##$DTYPP= 0\n\
##$NC_proc= 0\n\
##$OFFSET= 10\n\
##$SF= 500\n\
##$SW_p= 5000\n\
##$SI= 64\n\
##$AXNUC= <1H>\n\
##END=\n";

    fn two_peaks(floor: i32) -> Vec<u8> {
        let mut values = vec![floor; 64];
        values[12] = 1000;
        values[40] = 500;
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn spectrum(data_1r: &[u8]) -> Trace {
        let experiment = super::super::Experiment {
            procs: Some(PROCS),
            data_1r: Some(data_1r),
            ..super::super::Experiment::default()
        };
        super::super::read(experiment).unwrap().traces.remove(0)
    }

    fn at(peaks: &[Peak]) -> Vec<(f64, f64)> {
        peaks
            .iter()
            .map(|p| (p.x.unwrap(), p.height.unwrap()))
            .collect()
    }

    #[test]
    fn a_peaklist_strips_text_normalizes_and_caps() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<PeakList modified="2026-01-02T03:04:05">
  <PeakList1D>
    <PeakList1DHeader creator="alice" owner="lab_user" source="D:/data/alice/1"/>
    <Peak1D F1="1.2500" intensity="25.0" type="0" annotation="methyl" comment="secret"/>
    <Peak1D F1="7.2600" intensity="100.0" type="0" label="CDCl3"/>
    <Peak1D F1="3.8000" intensity="50.0" type="0"/>
    <Peak1D F1="0.9000" intensity="10.0" type="0"/>
  </PeakList1D>
</PeakList>"#;
        let peaks = normalize_and_cap(parse_peaklist_xml(xml).unwrap(), 3);
        assert_eq!(at(&peaks), vec![(7.26, 1.0), (3.8, 0.5), (1.25, 0.25)]);
        assert!(normalize_and_cap(parse_peaklist_xml(xml).unwrap(), 0).is_empty());
    }

    #[test]
    fn peaks_fall_back_to_the_spectrum_when_the_peaklist_is_absent_empty_or_broken() {
        let trace = spectrum(&two_peaks(10));
        let from_spectrum = picked(None, Some(&trace));
        assert_eq!(from_spectrum.len(), 2);
        assert!(from_spectrum[0].x > from_spectrum[1].x);
        assert!((from_spectrum[0].height.unwrap() - 1.0).abs() < 1e-9);
        assert!((from_spectrum[1].height.unwrap() - 0.5).abs() < 1e-9);
        for xml in [
            &b"<PeakList><PeakList1D/></PeakList>"[..],
            b"<not valid xml",
        ] {
            assert_eq!(picked(Some(xml), Some(&trace)), from_spectrum);
        }
        assert!(picked(Some(b"<not valid xml"), None).is_empty());
    }

    #[test]
    fn integral_regions_become_normalized_peaks_with_a_range() {
        let intrng = b"A 0.0\n8.50 7.90\n3.90 3.50\n5.00 5.00\ncomment line\n";
        assert_eq!(integral_regions(intrng), vec![(8.5, 7.9), (3.9, 3.5)]);

        let found = integrals(intrng, &spectrum(&two_peaks(0)));
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].start, found[0].end), (Some(8.5), Some(7.9)));
        assert!((found[0].area.unwrap() - 1.0).abs() < 1e-9);
        assert!((found[1].area.unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn an_integral_takes_its_baseline_from_the_flank_median() {
        let points: Vec<(f64, f64)> = (0..=100)
            .map(|i| {
                let ppm = f64::from(i) * 0.01;
                (
                    ppm,
                    if (0.4..=0.6).contains(&ppm) {
                        11.0
                    } else {
                        1.0
                    },
                )
            })
            .collect();
        let area = integral(&points, 0.4, 0.6, 0.05);
        assert!((area - 10.0 * 21.0).abs() < 1e-9, "{area}");
        assert_eq!(median(&mut []), None);
        assert_eq!(median(&mut [3.0, 1.0]), Some(2.0));
    }
}
