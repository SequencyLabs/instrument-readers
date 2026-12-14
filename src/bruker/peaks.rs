use serde::{Deserialize, Serialize};

use super::{Experiment, read};
use crate::binary::decode_text_auto;
use crate::bruker::bad;
use crate::error::{Kind, Result};
use crate::types::{Trace, prominent_peaks};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct BrukerPeak {
    pub ppm: f64,
    pub intensity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct BrukerIntegral {
    pub from_ppm: f64,
    pub to_ppm: f64,
    pub area: f64,
}

#[must_use]
pub fn extract_peaks_from_xy(ppm: &[f64], signal: &[f64], max_peaks: usize) -> Vec<BrukerPeak> {
    let (Some(&first), Some(&last)) = (ppm.first(), ppm.last()) else {
        return Vec::new();
    };
    if max_peaks == 0 || ppm.len() < 3 || ppm.len() != signal.len() {
        return Vec::new();
    }
    let min_spacing = ((first - last).abs() * 0.0005).max(0.005);
    let peaks = prominent_peaks(ppm, signal, max_peaks, min_spacing, 0.01)
        .into_iter()
        .map(|i| BrukerPeak {
            ppm: ppm[i],
            intensity: signal[i],
        })
        .filter(|p| p.ppm.is_finite() && p.intensity.is_finite() && p.intensity > 0.0)
        .collect();
    normalize_and_cap(peaks, max_peaks)
}

pub fn extract_peaks(
    peaklist_xml: Option<&[u8]>,
    experiment: Experiment<'_>,
    max_peaks: usize,
) -> Result<Vec<BrukerPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let from_xml = match peaklist_xml.map(parse_peaklist_xml) {
        Some(Ok(peaks)) if !peaks.is_empty() => return Ok(normalize_and_cap(peaks, max_peaks)),
        other => other,
    };
    if experiment.procs.is_some() && experiment.data_1r.is_some() {
        let Some(trace) = spectrum(experiment)? else {
            return Ok(Vec::new());
        };
        let (x, y): (Vec<f64>, Vec<f64>) = trace.points.into_iter().unzip();
        return Ok(extract_peaks_from_xy(&x, &y, max_peaks));
    }
    from_xml.transpose().map(|_| Vec::new())
}

fn parse_peaklist_xml(data: &[u8]) -> Result<Vec<BrukerPeak>> {
    let text = decode_text_auto(data);
    let doc = roxmltree::Document::parse(&text)
        .map_err(|e| bad(Kind::malformed(e.to_string())).in_file("peaklist.xml"))?;
    let number = |v: &str| v.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    Ok(doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Peak1D")
        .filter_map(|n| {
            Some(BrukerPeak {
                ppm: n
                    .attribute("F1")
                    .or_else(|| n.attribute("F1_ppm"))
                    .and_then(number)?,
                intensity: n.attribute("intensity").and_then(number)?,
            })
        })
        .collect())
}

pub fn extract_integrals(intrng: &[u8], experiment: Experiment<'_>) -> Result<Vec<BrukerIntegral>> {
    let regions = integral_regions(intrng);
    if regions.is_empty() {
        return Ok(Vec::new());
    }
    let Some(trace) = spectrum(experiment)? else {
        return Ok(Vec::new());
    };
    let mut out: Vec<BrukerIntegral> = regions
        .into_iter()
        .map(|(from_ppm, to_ppm)| BrukerIntegral {
            from_ppm,
            to_ppm,
            area: integral(&trace.points, to_ppm, from_ppm, 0.02),
        })
        .filter(|r| r.area.is_finite())
        .collect();
    let max_abs = out.iter().map(|r| r.area.abs()).fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for r in &mut out {
            r.area /= max_abs;
        }
    }
    Ok(out)
}

fn spectrum(experiment: Experiment<'_>) -> Result<Option<Trace>> {
    Ok(read(experiment)?.traces.into_iter().next())
}

fn normalize_and_cap(mut peaks: Vec<BrukerPeak>, max_peaks: usize) -> Vec<BrukerPeak> {
    if peaks.len() > max_peaks {
        peaks.sort_by(|a, b| {
            b.intensity
                .abs()
                .total_cmp(&a.intensity.abs())
                .then_with(|| b.ppm.total_cmp(&a.ppm))
        });
        peaks.truncate(max_peaks);
    }
    let max_abs = peaks
        .iter()
        .map(|p| p.intensity.abs())
        .fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for p in &mut peaks {
            p.intensity /= max_abs;
        }
    }
    peaks.sort_by(|a, b| b.ppm.total_cmp(&a.ppm));
    peaks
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

    fn pdata(data_1r: &[u8]) -> Experiment<'_> {
        Experiment {
            procs: Some(PROCS),
            data_1r: Some(data_1r),
            ..Experiment::default()
        }
    }

    #[test]
    fn parse_peaklist_xml_strips_text_normalizes_and_caps() {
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
        let peaks = extract_peaks(Some(xml), Experiment::default(), 3).unwrap();
        assert_eq!(peaks.len(), 3);
        assert!((peaks[0].ppm - 7.26).abs() < 1e-9);
        assert!((peaks[0].intensity - 1.0).abs() < 1e-9);
        assert!((peaks[1].ppm - 3.80).abs() < 1e-9);
        assert!((peaks[1].intensity - 0.5).abs() < 1e-9);
        assert!((peaks[2].ppm - 1.25).abs() < 1e-9);
        assert!((peaks[2].intensity - 0.25).abs() < 1e-9);
        assert!(
            extract_peaks(Some(xml), Experiment::default(), 0)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn extract_peaks_falls_back_to_pdata_when_peaklist_absent_or_empty() {
        let data_1r = two_peaks(10);
        let from_pdata = extract_peaks(None, pdata(&data_1r), 10).unwrap();
        assert_eq!(from_pdata.len(), 2);
        assert!(from_pdata[0].ppm > from_pdata[1].ppm);
        assert!((from_pdata[0].intensity - 1.0).abs() < 1e-9);
        assert!((from_pdata[1].intensity - 0.5).abs() < 1e-9);

        let empty_xml = b"<PeakList><PeakList1D/></PeakList>";
        assert_eq!(
            extract_peaks(Some(empty_xml), pdata(&data_1r), 10).unwrap(),
            from_pdata
        );

        let bad_xml = b"<not valid xml";
        assert!(extract_peaks(Some(bad_xml), Experiment::default(), 10).is_err());
        assert_eq!(
            extract_peaks(Some(bad_xml), pdata(&data_1r), 10).unwrap(),
            from_pdata
        );
    }

    #[test]
    fn integral_regions_and_extract_integrals_normalize_regions() {
        let intrng = b"A 0.0\n8.50 7.90\n3.90 3.50\n5.00 5.00\ncomment line\n";
        assert_eq!(integral_regions(intrng), vec![(8.5, 7.9), (3.9, 3.5)]);

        let data_1r = two_peaks(0);
        let integrals = extract_integrals(intrng, pdata(&data_1r)).unwrap();
        assert_eq!(integrals.len(), 2);
        assert!((integrals[0].from_ppm - 8.5).abs() < 1e-9);
        assert!((integrals[0].to_ppm - 7.9).abs() < 1e-9);
        assert!((integrals[0].area - 1.0).abs() < 1e-9);
        assert!((integrals[1].area - 0.5).abs() < 1e-9);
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
