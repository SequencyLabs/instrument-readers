use std::collections::BTreeMap;

use super::{ParsedRaw, ms_controller};
use crate::types::Peak;

fn sparse_median(entries: &[(usize, f64)], n: usize) -> f64 {
    let zeros = n.saturating_sub(entries.len());
    if zeros > n / 2 {
        return 0.0;
    }
    let mut vals: Vec<f64> = entries.iter().map(|&(_, v)| v).collect();
    vals.sort_by(f64::total_cmp);
    let at = |k: usize| {
        if k < zeros { 0.0 } else { vals[k - zeros] }
    };
    if n % 2 == 1 {
        at(n / 2)
    } else {
        0.5 * (at(n / 2 - 1) + at(n / 2))
    }
}

pub(super) fn strongest_ions(doc: &ParsedRaw, max_ions: usize) -> Vec<Peak> {
    const SMOOTH: usize = 5;
    const SKIP_START_MIN: f64 = 0.3;
    const SKIP_END_FRAC: f64 = 0.1;
    const MIN_MZ_GAP: f64 = 1.5;

    let Some(scans) = ms_controller(doc)
        .and_then(|c| c.ms.as_ref())
        .map(|m| &m.scans)
    else {
        return Vec::new();
    };
    let n = scans.len();
    if n == 0 || max_ions == 0 {
        return Vec::new();
    }

    let rt: Vec<f64> = scans.iter().map(|s| s.start_time_min).collect();
    let max_rt = rt.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    let mut bins: BTreeMap<i64, Vec<(usize, f64)>> = BTreeMap::new();
    for (scan_idx, scan) in scans.iter().enumerate() {
        for (&mz, &intensity) in scan.mz.iter().zip(&scan.intensity) {
            let mz_f = f64::from(mz);
            let int_f = f64::from(intensity);
            if !mz_f.is_finite() || !int_f.is_finite() || int_f <= 0.0 {
                continue;
            }
            let bin = (mz_f * 10.0).round() as i64;
            let list = bins.entry(bin).or_default();
            if let Some(last) = list.last_mut()
                && last.0 == scan_idx
            {
                last.1 += int_f;
            } else {
                list.push((scan_idx, int_f));
            }
        }
    }

    let mut candidates: Vec<(f64, f64, f64)> = Vec::with_capacity(bins.len());
    if n >= SMOOTH {
        let smooth_len = n - SMOOTH + 1;
        let max_keep_rt = max_rt * (1.0 - SKIP_END_FRAC);
        let in_window = |j: usize| {
            let t = rt[j + SMOOTH / 2];
            t >= SKIP_START_MIN && t <= max_keep_rt
        };
        let mut kept: Vec<bool> = (0..smooth_len).map(in_window).collect();
        if !kept.contains(&true) {
            kept.fill(true);
        }
        let mut rise = vec![0.0; n];
        for (bin, entries) in bins {
            let median = sparse_median(&entries, n);
            rise.fill(-median);
            for &(idx, val) in &entries {
                rise[idx] = val - median;
            }
            let mut window: f64 = rise[..SMOOTH].iter().sum();
            let mut best_height = f64::NEG_INFINITY;
            let mut best_rt = 0.0;
            for (j, &include) in kept.iter().enumerate() {
                if j > 0 {
                    window += rise[j + SMOOTH - 1] - rise[j - 1];
                }
                if include {
                    let avg = window / (SMOOTH as f64);
                    if avg > best_height {
                        best_height = avg;
                        best_rt = rt[j + SMOOTH / 2];
                    }
                }
            }
            if best_height > 0.0 {
                candidates.push((bin as f64 / 10.0, best_height, best_rt));
            }
        }
    } else {
        for (bin, entries) in bins {
            let mut best_height = 0.0;
            let mut best_rt = 0.0;
            for &(idx, val) in &entries {
                if val > best_height {
                    best_height = val;
                    best_rt = rt[idx];
                }
            }
            if best_height > 0.0 {
                candidates.push((bin as f64 / 10.0, best_height, best_rt));
            }
        }
    }

    candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.total_cmp(&b.0)));

    let mut picked: Vec<(f64, f64, f64)> = Vec::with_capacity(max_ions.min(candidates.len()));
    for (mz, height, apex_rt) in candidates {
        if picked.len() == max_ions {
            break;
        }
        if picked.iter().all(|&(m, _, _)| (mz - m).abs() >= MIN_MZ_GAP) {
            picked.push((mz, height, apex_rt));
        }
    }

    let Some(&(_, top_height, _)) = picked.first() else {
        return Vec::new();
    };
    picked
        .into_iter()
        .map(|(mz, height, rt_min)| Peak {
            rt_min: Some(rt_min),
            height: Some(100.0 * height / top_height),
            x: Some(mz),
            ..Peak::default()
        })
        .collect()
}
